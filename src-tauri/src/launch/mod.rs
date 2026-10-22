//! Game launch: pre-flight checks, process spawn, live logs, exit handling.

pub mod args;
pub mod crash;

use crate::auth;
use crate::error::{AppError, AppResult};
use crate::install;
use crate::instance::{self, Instance};
use crate::java;
use crate::meta::mojang::Env;
use crate::settings;
use crate::state::{AppState, RunningGame};
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use tokio::io::AsyncBufReadExt;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    /// `INFO` | `WARN` | `ERROR` | `DEBUG` | `FATAL` | `STDERR`
    pub level: String,
    pub text: String,
}

const LOG_BUFFER: usize = 5000;

fn logs() -> &'static Mutex<HashMap<String, VecDeque<LogLine>>> {
    static L: OnceLock<Mutex<HashMap<String, VecDeque<LogLine>>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn get_logs(instance_id: &str) -> Vec<LogLine> {
    logs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(instance_id)
        .map(|d| d.iter().cloned().collect())
        .unwrap_or_default()
}

/// Drop the in-memory log buffer of an instance (e.g. after it is deleted).
pub fn clear_logs(instance_id: &str) {
    logs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(instance_id);
}

fn push_logs(instance_id: &str, lines: &[LogLine]) {
    let mut map = logs().lock().unwrap_or_else(|e| e.into_inner());
    let d = map.entry(instance_id.to_string()).or_default();
    for l in lines {
        if d.len() >= LOG_BUFFER {
            d.pop_front();
        }
        d.push_back(l.clone());
    }
}

/// Converts the log4j XML event stream (used by Mojang's logging config) and
/// plain text into log lines.
#[derive(Default)]
pub struct LogParser {
    in_event: bool,
    level: String,
    thread: String,
    buf: String,
}

impl LogParser {
    pub fn feed(&mut self, line: &str, stderr: bool) -> Vec<LogLine> {
        let t = line.trim_start();
        if !self.in_event && t.starts_with("<log4j:Event") {
            self.in_event = true;
            self.level = attr(t, "level").unwrap_or_else(|| "INFO".into());
            self.thread = attr(t, "thread").unwrap_or_default();
            self.buf.clear();
            if !t.contains("</log4j:Event>") {
                return vec![];
            }
        }
        if self.in_event {
            self.buf.push_str(line);
            self.buf.push('\n');
            if t.contains("</log4j:Event>") {
                self.in_event = false;
                let mut out = Vec::new();
                for tag in ["log4j:Message", "log4j:Throwable"] {
                    if let Some(text) = cdata(&self.buf, tag) {
                        for l in text.lines() {
                            out.push(LogLine {
                                level: self.level.clone(),
                                text: if tag == "log4j:Message" && !self.thread.is_empty() {
                                    format!("[{}/{}] {}", self.thread, self.level, l)
                                } else {
                                    l.to_string()
                                },
                            });
                        }
                    }
                }
                return out;
            }
            return vec![];
        }
        let level = if stderr {
            "STDERR"
        } else if line.contains("/ERROR]") || line.contains("[ERROR]") {
            "ERROR"
        } else if line.contains("/WARN]") || line.contains("[WARN]") {
            "WARN"
        } else if line.contains("/FATAL]") {
            "FATAL"
        } else {
            "INFO"
        };
        vec![LogLine {
            level: level.into(),
            text: line.to_string(),
        }]
    }
}

fn attr(s: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = s.find(&key)? + key.len();
    let end = s[start..].find('"')?;
    Some(xml_unescape(&s[start..start + end]))
}

fn cdata(s: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = s.find(&open)? + open.len();
    let end = s[start..].find(&close)? + start;
    let inner = s[start..end].trim();
    let inner = inner
        .strip_prefix("<![CDATA[")
        .and_then(|x| x.strip_suffix("]]>"))
        .map(String::from)
        .unwrap_or_else(|| xml_unescape(inner));
    Some(inner)
}

fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreflightReport {
    pub ok: bool,
    pub java: Option<java::JavaInstall>,
    pub java_requirement: Option<java::JavaRequirement>,
    pub max_mb: u32,
    pub min_mb: Option<u32>,
    pub warnings: Vec<String>,
    /// Blocking problem codes: `needs_install` | `incomplete` | `java_missing` | `no_account` | `running` | `busy`
    pub problems: Vec<(String, String)>,
    pub command_preview: Option<Vec<String>>,
}

fn mod_count(game: &Path) -> usize {
    std::fs::read_dir(game.join("mods"))
        .map(|r| {
            r.filter_map(|e| e.ok())
                .filter(|e| e.file_name().to_string_lossy().ends_with(".jar"))
                .count()
        })
        .unwrap_or(0)
}

pub struct Prepared {
    pub inst: Instance,
    pub version: crate::meta::mojang::VersionJson,
    pub java: java::JavaInstall,
    pub max_mb: u32,
    pub min_mb: Option<u32>,
    pub eff: settings::Effective,
}

/// All checks before launch. Returns a report; `Prepared` only when launchable.
pub async fn preflight(
    state: &AppState,
    instance_id: &str,
    account_id: Option<&str>,
) -> AppResult<(PreflightReport, Option<Prepared>)> {
    let inst = instance::get(&state.db, instance_id)?;
    let g = state.settings();
    let eff = settings::effective(&g, &inst.settings);
    let mut r = PreflightReport {
        ok: false,
        java: None,
        java_requirement: None,
        max_mb: eff.memory.max_mb,
        min_mb: eff.memory.min_mb,
        warnings: vec![],
        problems: vec![],
        command_preview: None,
    };
    if state.is_running(&inst.id) {
        r.problems.push(("running".into(), "该实例已在运行".into()));
    }
    if let Some(j) = state.jobs.active_for_instance(&inst.id) {
        r.problems
            .push(("busy".into(), format!("正在进行：{}", j.title)));
    }
    let acct = match account_id {
        Some(id) => Some(auth::get(&state.db, id)?),
        None => auth::active(&state.db)?,
    };
    if acct.is_none() {
        r.problems
            .push(("no_account".into(), "请先添加一个账户（正版或离线）".into()));
    }
    let Some(vid) = inst
        .version_id
        .clone()
        .filter(|_| inst.install_state == "ready")
    else {
        r.problems
            .push(("needs_install".into(), "实例尚未安装完成".into()));
        return Ok((r, None));
    };
    let version = match install::resolve_version(&state.paths, &vid) {
        Ok(v) => v,
        Err(e) => {
            r.problems.push(("incomplete".into(), e.message));
            return Ok((r, None));
        }
    };
    if let Err(e) = install::verify_libraries_present(&state.paths, &version) {
        r.problems.push(("incomplete".into(), e.message));
    }
    let req = install::java_requirement(&version, &inst);
    let list = state.java_list(false).await;
    let choice = java::select(&list, &req, &Env::current(), eff.java_path.as_deref());
    r.warnings.extend(choice.warnings.clone());
    r.java_requirement = Some(req.clone());
    let (total, _) = java::system_memory();
    let game = state.paths.game_dir(&inst.dir_name);
    if eff.auto_memory {
        let rec = java::recommend_memory(total, inst.loader != "vanilla", mod_count(&game));
        r.max_mb = rec.recommended_mb;
        r.min_mb = None;
    }
    if let Some(j) = &choice.java
        && !j.is_64bit()
        && r.max_mb > 1536
        && eff.auto_memory
    {
        r.max_mb = 1024;
    }
    r.warnings.extend(java::memory_warnings(
        r.max_mb,
        r.min_mb,
        total,
        choice.java.as_ref(),
    ));
    match choice.java {
        Some(j) => r.java = Some(j),
        None => r.problems.push((
            "java_missing".into(),
            format!("没有找到合适的 Java：{}", req.reason),
        )),
    }
    r.ok = r.problems.is_empty();
    let prepared = if r.ok {
        Some(Prepared {
            inst,
            version,
            java: r.java.clone().expect("java checked"),
            max_mb: r.max_mb,
            min_mb: r.min_mb,
            eff,
        })
    } else {
        None
    };
    Ok((r, prepared))
}

fn extract_natives(natives: &[(PathBuf, Vec<String>)], dir: &Path) -> AppResult<()> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir)?;
    for (jar, exclude) in natives {
        let mut ex = exclude.clone();
        ex.push("META-INF/".into());
        crate::archive::extract(jar, dir, None, &ex)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExitInfo {
    pub instance_id: String,
    pub code: Option<i32>,
    pub crashed: bool,
    pub crash_report: Option<String>,
    pub findings: Vec<crash::Finding>,
    pub duration_secs: i64,
}

pub async fn launch(
    state: Arc<AppState>,
    instance_id: &str,
    account_id: Option<&str>,
) -> AppResult<RunningGame> {
    let _launch_guard = state.begin_launch(instance_id)?;
    let (report, prepared) = preflight(&state, instance_id, account_id).await?;
    let Some(p) = prepared else {
        let (code, msg) = report
            .problems
            .first()
            .cloned()
            .unwrap_or(("error".into(), "无法启动".into()));
        return Err(AppError::new(&code, msg));
    };
    let g = state.settings();
    let acct = match account_id {
        Some(id) => auth::get(&state.db, id)?,
        None => {
            auth::active(&state.db)?.ok_or_else(|| AppError::new("no_account", "请先添加账户"))?
        }
    };
    let auth_info =
        auth::launch_auth(&state.db, &state.client(), &g.msa_client_id, &acct.id).await?;
    let paths = &state.paths;
    let game_dir = paths.game_dir(&p.inst.dir_name);
    for sub in instance::GAME_SUBDIRS {
        std::fs::create_dir_all(game_dir.join(sub))?;
    }
    if p.eff.backup_before_launch {
        let backup_paths = paths.clone();
        let inst = p.inst.clone();
        let result = tokio::task::spawn_blocking(move || {
            crate::backups::backup_all_worlds(&backup_paths, &inst, g.max_backups)
        })
        .await;
        if !matches!(result, Ok(Ok(_))) {
            tracing::warn!("pre-launch backup failed: {result:?}");
        }
    }
    let spec = args::LaunchSpec {
        version: p.version.clone(),
        paths: paths.clone(),
        instance_dir_name: p.inst.dir_name.clone(),
        java_path: PathBuf::from(&p.java.path),
        auth: auth_info,
        max_mb: p.max_mb,
        min_mb: p.min_mb,
        width: p.eff.window.width,
        height: p.eff.window.height,
        fullscreen: p.eff.window.fullscreen,
        jvm_args: args::split_args(&p.eff.jvm_args).map_err(AppError::invalid)?,
        game_args: args::split_args(&p.eff.game_args).map_err(AppError::invalid)?,
        join_server: p.eff.join_server.clone(),
        env: Env::current(),
    };
    let cmd = args::build(&spec)?;
    let natives = cmd.natives.clone();
    let natives_dir = cmd.natives_dir.clone();
    tokio::task::spawn_blocking(move || extract_natives(&natives, &natives_dir))
        .await
        .map_err(|e| AppError::new("internal", "解压 natives 失败").with_detail(e))??;
    tracing::info!("launching {} with java {}", p.inst.name, p.java.path);
    tracing::debug!("args: {}", crate::redact::redact(&cmd.args.join(" ")));

    let mut c = tokio::process::Command::new(&cmd.program);
    c.args(&cmd.args)
        .current_dir(&cmd.cwd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(false);
    #[cfg(windows)]
    c.creation_flags(0x0800_0000);
    let mut child = c
        .spawn()
        .map_err(|e| AppError::new("spawn", "无法启动 Java 进程").with_detail(e))?;
    let pid = child.id().unwrap_or(0);
    let started = crate::db::now();
    let rg = RunningGame {
        instance_id: p.inst.id.clone(),
        pid,
        started_at: started,
    };
    state
        .running
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(p.inst.id.clone(), rg.clone());
    logs()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(p.inst.id.clone(), VecDeque::new());
    state.emit("game://started", &rg);

    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(bool, String)>();
    // Read raw bytes and decode lossily: a line in an unexpected encoding must
    // never stop the reader, or the child would block on a full pipe.
    if let Some(out) = child.stdout.take() {
        tokio::spawn(pump_lines(out, false, tx.clone()));
    }
    if let Some(err) = child.stderr.take() {
        tokio::spawn(pump_lines(err, true, tx.clone()));
    }
    drop(tx);
    // batch log events to keep IPC cheap
    let st = state.clone();
    let iid = p.inst.id.clone();
    let log_task = tokio::spawn(async move {
        let mut parser = LogParser::default();
        let mut batch: Vec<LogLine> = Vec::new();
        let mut tick = tokio::time::interval(std::time::Duration::from_millis(150));
        loop {
            tokio::select! {
                m = rx.recv() => match m {
                    Some((is_err, line)) => batch.extend(parser.feed(&crate::redact::redact_secrets(&line), is_err)),
                    None => break,
                },
                _ = tick.tick() => {
                    if !batch.is_empty() {
                        push_logs(&iid, &batch);
                        st.emit("game://log", serde_json::json!({"instanceId": iid, "lines": batch}));
                        batch.clear();
                    }
                }
            }
        }
        if !batch.is_empty() {
            push_logs(&iid, &batch);
            st.emit(
                "game://log",
                serde_json::json!({"instanceId": iid, "lines": batch}),
            );
        }
    });

    let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<()>();
    state
        .kill
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(p.inst.id.clone(), kill_tx);
    window_on_launch(&state, &p.eff.launcher_visibility);

    let st = state.clone();
    let inst = p.inst.clone();
    let restore = p.eff.restore_on_exit;
    let visibility = p.eff.launcher_visibility.clone();
    tokio::spawn(async move {
        let mut user_stopped = false;
        let status = tokio::select! {
            s = child.wait() => s.ok(),
            _ = kill_rx => {
                user_stopped = true;
                let _ = child.kill().await;
                child.wait().await.ok()
            }
        };
        let _ = log_task.await;
        let ended = crate::db::now();
        let code = status.and_then(|s| s.code());
        st.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&inst.id);
        st.kill
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&inst.id);
        let _ = instance::record_play(&st.db, &inst.id, started, ended, code);
        let game_dir = st.paths.game_dir(&inst.dir_name);
        let crash_report = newest_crash_report(&game_dir, started);
        // Stopping from the launcher is not a crash, unless the game wrote a crash report.
        let crashed =
            crash_report.is_some() || (!user_stopped && code.map(|c| c != 0).unwrap_or(true));
        let mut text: String = get_logs(&inst.id)
            .iter()
            .rev()
            .take(800)
            .map(|l| l.text.clone())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        if let Some(cr) = &crash_report
            && let Ok(t) = std::fs::read_to_string(cr)
        {
            text.push('\n');
            text.push_str(&t);
        }
        let findings = if crashed {
            crash::analyze(&text)
        } else {
            vec![]
        };
        let info = ExitInfo {
            instance_id: inst.id.clone(),
            code,
            crashed,
            crash_report: crash_report.map(|p| p.to_string_lossy().to_string()),
            findings,
            duration_secs: ended - started,
        };
        tracing::info!("game {} exited with {:?}", inst.name, code);
        st.emit("game://exited", &info);
        st.emit("instances://changed", &inst.id);
        if restore && visibility != "keep" {
            restore_window(&st);
        }
    });
    Ok(rg)
}

async fn pump_lines<R: tokio::io::AsyncRead + Unpin>(
    r: R,
    is_err: bool,
    tx: tokio::sync::mpsc::UnboundedSender<(bool, String)>,
) {
    let mut r = tokio::io::BufReader::new(r);
    let mut buf = Vec::with_capacity(512);
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                let _ = tx.send((is_err, String::from_utf8_lossy(&buf).into_owned()));
            }
        }
    }
}

pub fn kill(state: &AppState, instance_id: &str) -> AppResult<()> {
    match state
        .kill
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(instance_id)
    {
        Some(tx) => {
            let _ = tx.send(());
            Ok(())
        }
        None => Err(AppError::invalid("游戏未在运行")),
    }
}

pub fn newest_crash_report(game_dir: &Path, since: i64) -> Option<PathBuf> {
    let dir = game_dir.join("crash-reports");
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for e in std::fs::read_dir(dir).ok()?.filter_map(|e| e.ok()) {
        let m = e.metadata().ok()?;
        let t = m.modified().ok()?;
        let secs = t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        if secs + 2 < since {
            continue;
        }
        if best.as_ref().map(|(bt, _)| t > *bt).unwrap_or(true) {
            best = Some((t, e.path()));
        }
    }
    best.map(|(_, p)| p)
}

fn window_on_launch(state: &AppState, visibility: &str) {
    use tauri::Manager;
    let Some(app) = state.app.get() else { return };
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    match visibility {
        "minimize" => {
            let _ = w.minimize();
        }
        "hide" => {
            let _ = w.hide();
        }
        _ => {}
    }
}

fn restore_window(state: &AppState) {
    use tauri::Manager;
    let Some(app) = state.app.get() else { return };
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_log4j_xml_events() {
        let mut p = LogParser::default();
        let lines = [
            r#"<log4j:Event logger="net.minecraft.client.Minecraft" timestamp="1" level="WARN" thread="Render thread">"#,
            r#"  <log4j:Message><![CDATA[Setting user: Steve]]></log4j:Message>"#,
            r#"  <log4j:Throwable><![CDATA[java.lang.Exception: x"#,
            r#"	at a.b(c.java:1)]]></log4j:Throwable>"#,
            r#"</log4j:Event>"#,
        ];
        let mut out = vec![];
        for l in lines {
            out.extend(p.feed(l, false));
        }
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].level, "WARN");
        assert_eq!(out[0].text, "[Render thread/WARN] Setting user: Steve");
        assert!(out[2].text.contains("at a.b"));
    }

    #[test]
    fn clear_logs_drops_the_buffer() {
        push_logs(
            "deleted-instance",
            &[LogLine {
                level: "INFO".into(),
                text: "x".into(),
            }],
        );
        assert_eq!(get_logs("deleted-instance").len(), 1);
        clear_logs("deleted-instance");
        assert!(get_logs("deleted-instance").is_empty());
        assert!(!logs().lock().unwrap().contains_key("deleted-instance"));
    }

    #[test]
    fn parses_plain_lines() {
        let mut p = LogParser::default();
        assert_eq!(
            p.feed("[12:00:00] [main/ERROR]: boom", false)[0].level,
            "ERROR"
        );
        assert_eq!(p.feed("Exception", true)[0].level, "STDERR");
    }
}
