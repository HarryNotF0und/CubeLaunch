//! Tauri command surface. Thin wrappers: validation and orchestration live in the
//! core modules so they can be tested without the UI.

use crate::auth::{self, Account};
use crate::backups;
use crate::error::{AppError, AppResult};
use crate::install;
use crate::instance::{self, CopyOptions, DeletePreview, Instance, InstancePatch, NewInstance};
use crate::java::{self, JavaInstall};
use crate::jobs::JobSnapshot;
use crate::launch;
use crate::meta::loaders::{self, LoaderVersion};
use crate::settings::GlobalSettings;
use crate::state::{AppState, RunningGame};
use serde::Serialize;
use serde_json::json;
use std::sync::{Arc, Mutex, OnceLock};
use tauri::State;
use tokio_util::sync::CancellationToken;

type S<'a> = State<'a, Arc<AppState>>;

// ------------------------------------------------------------------ system

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub app_version: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub total_memory_mb: u64,
    pub available_memory_mb: u64,
    pub data_dir: String,
    pub db_schema: i64,
}

#[tauri::command]
pub fn system_info(state: S) -> AppResult<SystemInfo> {
    let env = crate::meta::mojang::Env::current();
    let (t, a) = java::system_memory();
    Ok(SystemInfo {
        app_version: env!("CARGO_PKG_VERSION").into(),
        os: env.os,
        os_version: env.os_version,
        arch: env.arch,
        total_memory_mb: t,
        available_memory_mb: a,
        data_dir: state.paths.root.to_string_lossy().into(),
        db_schema: state.db.schema_version()?,
    })
}

#[tauri::command]
pub fn get_settings(state: S) -> GlobalSettings {
    state.settings()
}

#[tauri::command]
pub fn save_settings(state: S, settings: GlobalSettings) -> AppResult<GlobalSettings> {
    state.save_settings(settings)?;
    Ok(state.settings())
}

#[tauri::command]
pub fn reset_settings(state: S) -> AppResult<GlobalSettings> {
    let mut d = GlobalSettings::default();
    // keep identity-like values the user configured explicitly
    let cur = state.settings();
    d.msa_client_id = cur.msa_client_id;
    d.selected_instance = cur.selected_instance;
    state.save_settings(d)?;
    Ok(state.settings())
}

// ------------------------------------------------------------------ versions

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionEntry {
    pub id: String,
    pub kind: String,
    pub release_time: String,
    pub installed: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionList {
    pub latest_release: String,
    pub latest_snapshot: String,
    pub versions: Vec<VersionEntry>,
}

#[tauri::command]
pub async fn list_versions(state: S<'_>, force: bool) -> AppResult<VersionList> {
    let m = install::manifest(&state, force).await?;
    Ok(VersionList {
        latest_release: m.latest.release,
        latest_snapshot: m.latest.snapshot,
        versions: m
            .versions
            .into_iter()
            .map(|v| VersionEntry {
                installed: state.paths.version_jar(&v.id).exists(),
                id: v.id,
                kind: v.kind,
                release_time: v.release_time,
            })
            .collect(),
    })
}

#[tauri::command]
pub async fn loader_versions(
    state: S<'_>,
    loader: String,
    mc: String,
) -> AppResult<Vec<LoaderVersion>> {
    loaders::versions_for(&state.client(), &state.paths.meta_cache_dir(), &loader, &mc).await
}

// ------------------------------------------------------------------ instances

#[tauri::command]
pub fn list_instances(state: S) -> AppResult<Vec<Instance>> {
    instance::list(&state.db)
}

#[tauri::command]
pub fn get_instance(state: S, id: String) -> AppResult<Instance> {
    instance::get(&state.db, &id)
}

pub fn submit_install(state: &Arc<AppState>, inst: &Instance, verify: bool) -> AppResult<String> {
    submit_install_reusing(state, inst, verify, &[])
}

/// Like [`submit_install`], reusing verified game files from `local_roots`
/// (another launcher's folders) before downloading.
pub fn submit_install_reusing(
    state: &Arc<AppState>,
    inst: &Instance,
    verify: bool,
    local_roots: &[std::path::PathBuf],
) -> AppResult<String> {
    let title = if verify {
        format!("修复 {}", inst.name)
    } else {
        format!("安装 {}", inst.name)
    };
    state.jobs.submit(
        "install_instance",
        &title,
        Some(&inst.id),
        json!({"instanceId": inst.id, "verify": verify, "localRoots": local_roots}),
    )
}

#[tauri::command(async)]
pub fn create_instance(state: S, data: NewInstance) -> AppResult<Instance> {
    let inst = instance::create(&state.db, &state.paths, &data)?;
    submit_install(&state, &inst, false)?;
    state.emit("instances://changed", &inst.id);
    Ok(inst)
}

#[tauri::command]
pub fn update_instance(state: S, id: String, patch: InstancePatch) -> AppResult<Instance> {
    let i = instance::update(&state.db, &id, &patch)?;
    state.emit("instances://changed", &id);
    Ok(i)
}

#[tauri::command]
pub async fn set_instance_icon(
    state: S<'_>,
    id: String,
    path: Option<String>,
) -> AppResult<Instance> {
    let inst = instance::get(&state.db, &id)?;
    let dest = state.paths.instance_dir(&inst.dir_name).join("icon.png");
    let icon = match path {
        Some(p) => {
            let meta = std::fs::metadata(&p)?;
            if meta.len() > 2 * 1024 * 1024 {
                return Err(AppError::invalid("图标文件不能超过 2 MB"));
            }
            std::fs::copy(&p, &dest)?;
            "custom".to_string()
        }
        None => {
            let _ = std::fs::remove_file(&dest);
            String::new()
        }
    };
    instance::update(
        &state.db,
        &id,
        &InstancePatch {
            icon: Some(icon),
            ..Default::default()
        },
    )
}

#[tauri::command(async)]
pub fn instance_icon_data(state: S, id: String) -> AppResult<Option<String>> {
    use base64::Engine;
    let inst = instance::get(&state.db, &id)?;
    let p = state.paths.instance_dir(&inst.dir_name).join("icon.png");
    match std::fs::read(&p) {
        Ok(b) => Ok(Some(format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(b)
        ))),
        Err(_) => Ok(None),
    }
}

#[tauri::command]
pub async fn copy_instance(state: S<'_>, id: String, options: CopyOptions) -> AppResult<Instance> {
    state
        .inner()
        .blocking(move |state| {
            let _guard = state.begin_instance_operation(&id)?;
            state.ensure_no_active_job(&id)?;
            let i = instance::copy(&state.db, &state.paths, &id, &options)?;
            state.emit("instances://changed", &i.id);
            Ok(i)
        })
        .await
}

#[tauri::command]
pub async fn delete_preview(state: S<'_>, id: String) -> AppResult<DeletePreview> {
    state
        .inner()
        .blocking(move |state| instance::delete_preview(&state.db, &state.paths, &id))
        .await
}

#[tauri::command]
pub async fn delete_instance(state: S<'_>, id: String) -> AppResult<()> {
    state
        .inner()
        .blocking(move |state| {
            let _guard = state.begin_instance_operation(&id)?;
            state.ensure_no_active_job(&id)?;
            instance::delete(&state.db, &state.paths, &id)?;
            crate::launch::clear_logs(&id);
            state.emit("instances://changed", &id);
            Ok(())
        })
        .await
}

#[tauri::command]
pub fn instance_path(state: S, id: String, sub: Option<String>) -> AppResult<String> {
    let inst = instance::get(&state.db, &id)?;
    let base = state.paths.game_dir(&inst.dir_name);
    let p = match sub.filter(|s| !s.is_empty()) {
        Some(s) => {
            crate::paths::safe_join(&base, &s).ok_or_else(|| AppError::invalid("路径无效"))?
        }
        None => base,
    };
    std::fs::create_dir_all(&p)?;
    Ok(p.to_string_lossy().into())
}

#[tauri::command(async)]
pub fn repair_instance(state: S, id: String) -> AppResult<String> {
    let inst = instance::get(&state.db, &id)?;
    state.ensure_not_running(&id)?;
    submit_install(&state, &inst, true)
}

/// Change (or remove) the main loader. Configs are backed up first; the change is
/// rolled back in the database if the reinstall job cannot be submitted.
#[tauri::command]
pub async fn change_loader(
    state: S<'_>,
    id: String,
    loader: String,
    loader_version: Option<String>,
) -> AppResult<String> {
    state
        .inner()
        .blocking(move |state| {
            let inst = instance::get(&state.db, &id)?;
            let mut guard = state.begin_instance_operation(&id)?;
            state.ensure_no_active_job(&id)?;
            instance::validate_loader(&loader)?;
            if loader != "vanilla" && loader_version.as_deref().unwrap_or("").is_empty() {
                return Err(AppError::invalid("请选择加载器版本"));
            }
            let game = state.paths.game_dir(&inst.dir_name);
            let backup = state.paths.backups_dir(&inst.dir_name).join(format!(
                "loader-change__{}-{}.zip",
                chrono::Local::now().format("%Y%m%d-%H%M%S"),
                uuid::Uuid::new_v4().simple()
            ));
            crate::archive::zip_dir(&game, &backup, &|rel| {
                rel.starts_with("config") || rel.starts_with("mods") || rel == "options.txt"
            })?;
            instance::set_loader(&state.db, &id, &loader, loader_version.as_deref())?;
            // The old version id belongs to the old loader: until the new install
            // succeeds the instance must not be launchable as "ready".
            instance::set_version_state(&state.db, &id, "pending", None)?;
            match guard.handoff(|| submit_install(&state, &instance::get(&state.db, &id)?, false)) {
                Ok(j) => Ok(j),
                Err(e) => {
                    instance::set_loader(
                        &state.db,
                        &id,
                        &inst.loader,
                        inst.loader_version.as_deref(),
                    )?;
                    instance::set_version_state(
                        &state.db,
                        &id,
                        &inst.install_state,
                        inst.version_id.as_deref(),
                    )?;
                    Err(e)
                }
            }
        })
        .await
}

// ------------------------------------------------------------------ jobs

#[tauri::command]
pub fn list_jobs(state: S) -> Vec<JobSnapshot> {
    state.jobs.snapshots()
}

#[tauri::command(async)]
pub fn job_action(state: S, id: String, action: String) -> AppResult<Option<String>> {
    match action.as_str() {
        "pause" => state.jobs.pause(&id).map(|_| None),
        "resume" => state.jobs.resume(&id).map(|_| None),
        "cancel" => state.jobs.cancel(&id).map(|_| None),
        "retry" => state.jobs.retry(&id).map(Some),
        "remove" => state.jobs.remove(&id).map(|_| None),
        _ => Err(AppError::invalid("未知操作")),
    }
}

#[tauri::command]
pub fn clear_jobs(state: S) -> AppResult<()> {
    state.jobs.clear_finished()
}

// ------------------------------------------------------------------ java

#[tauri::command]
pub async fn list_java(state: S<'_>, refresh: bool) -> AppResult<Vec<JavaInstall>> {
    Ok(state.java_list(refresh).await)
}

#[tauri::command]
pub async fn probe_java(path: String) -> AppResult<JavaInstall> {
    tokio::task::spawn_blocking(move || java::probe(std::path::Path::new(&path), "system"))
        .await
        .map_err(|e| AppError::new("internal", "检测失败").with_detail(e))?
        .ok_or_else(|| AppError::invalid("该路径不是可用的 Java 可执行文件"))
}

#[tauri::command(async)]
pub fn install_java(state: S, major: u32) -> AppResult<String> {
    let comp = install::component_for_major(major);
    state.jobs.submit(
        "install_java",
        &format!("下载 Java {major}"),
        None,
        json!({"component": comp}),
    )
}

#[tauri::command(async)]
pub fn memory_info(state: S, instance_id: Option<String>) -> AppResult<java::MemoryInfo> {
    let (total, avail) = java::system_memory();
    let (modded, mods) = match instance_id {
        Some(id) => {
            let i = instance::get(&state.db, &id)?;
            let n = std::fs::read_dir(state.paths.game_dir(&i.dir_name).join("mods"))
                .map(|r| r.count())
                .unwrap_or(0);
            (i.loader != "vanilla", n)
        }
        None => (false, 0),
    };
    let mut m = java::recommend_memory(total, modded, mods);
    m.available_mb = avail;
    Ok(m)
}

#[tauri::command]
pub fn memory_warnings(max_mb: u32, min_mb: Option<u32>) -> Vec<String> {
    let (total, _) = java::system_memory();
    java::memory_warnings(max_mb, min_mb, total, None)
}

// ------------------------------------------------------------------ accounts

#[tauri::command]
pub fn list_accounts(state: S) -> AppResult<Vec<Account>> {
    auth::list(&state.db)
}

#[tauri::command(async)]
pub fn add_offline_account(state: S, name: String) -> AppResult<Account> {
    auth::add_offline(&state.db, name.trim())
}

#[tauri::command]
pub fn set_active_account(state: S, id: String) -> AppResult<()> {
    auth::set_active(&state.db, &id)
}

#[tauri::command(async)]
pub fn remove_account(state: S, id: String) -> AppResult<()> {
    auth::remove(&state.db, &id)
}

#[tauri::command]
pub async fn refresh_account(state: S<'_>, id: String) -> AppResult<Account> {
    let cid = state.settings().msa_client_id;
    auth::refresh(&state.db, &state.client(), &cid, &id).await
}

fn login_cancel() -> &'static Mutex<Option<CancellationToken>> {
    static C: OnceLock<Mutex<Option<CancellationToken>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(None))
}

/// Start Microsoft device-code login. Progress is reported via `auth://status`.
#[tauri::command]
pub async fn msa_login_start(state: S<'_>) -> AppResult<auth::DeviceCode> {
    let st = state.inner().clone();
    let cid = st.settings().msa_client_id;
    let dc = auth::start_device_code(&st.client(), &cid).await?;
    let token = CancellationToken::new();
    if let Some(old) = login_cancel()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .replace(token.clone())
    {
        old.cancel();
    }
    let dc2 = dc.clone();
    crate::rt::spawn(async move {
        let client = st.client();
        let r = async {
            let (access, refresh) = auth::poll_device_code(&client, &cid, &dc2, &token).await?;
            st.emit("auth://status", json!({"state": "verifying"}));
            auth::finish_msa_login(&st.db, &client, &access, &refresh).await
        }
        .await;
        match r {
            Ok(a) => st.emit("auth://status", json!({"state": "success", "account": a})),
            Err(e) if e.is_cancelled() => {}
            Err(e) => st.emit("auth://status", json!({"state": "error", "error": e})),
        }
    });
    Ok(dc)
}

#[tauri::command]
pub fn msa_login_cancel() {
    if let Some(t) = login_cancel()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
    {
        t.cancel();
    }
}

// ------------------------------------------------------------------ launch

#[tauri::command]
pub async fn preflight(state: S<'_>, id: String) -> AppResult<launch::PreflightReport> {
    let (mut r, p) = launch::preflight(&state, &id, None).await?;
    if let Some(p) = p {
        // Show the final command (with placeholder credentials) so users can verify memory/args.
        let spec = launch::args::LaunchSpec {
            version: p.version,
            paths: state.paths.clone(),
            instance_dir_name: p.inst.dir_name,
            java_path: p.java.path.clone().into(),
            auth: launch::args::AuthInfo {
                name: "<player>".into(),
                uuid: "<uuid>".into(),
                access_token: "<token>".into(),
                xuid: String::new(),
                user_type: "msa".into(),
            },
            max_mb: p.max_mb,
            min_mb: p.min_mb,
            width: p.eff.window.width,
            height: p.eff.window.height,
            fullscreen: p.eff.window.fullscreen,
            jvm_args: launch::args::split_args(&p.eff.jvm_args).unwrap_or_default(),
            game_args: launch::args::split_args(&p.eff.game_args).unwrap_or_default(),
            join_server: p.eff.join_server,
            env: crate::meta::mojang::Env::current(),
        };
        if let Ok(c) = launch::args::build(&spec) {
            let mut v = vec![c.program.to_string_lossy().to_string()];
            v.extend(c.args);
            r.command_preview = Some(v);
        }
    }
    Ok(r)
}

#[tauri::command]
pub async fn launch_instance(state: S<'_>, id: String) -> AppResult<RunningGame> {
    let st = state.inner().clone();
    let mut g = st.settings();
    g.selected_instance = Some(id.clone());
    let _ = st.save_settings(g);
    launch::launch(st, &id, None).await
}

#[tauri::command]
pub fn kill_game(state: S, id: String) -> AppResult<()> {
    launch::kill(&state, &id)
}

#[tauri::command]
pub fn running_games(state: S) -> Vec<RunningGame> {
    state
        .running
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .cloned()
        .collect()
}

#[tauri::command]
pub fn game_logs(id: String) -> Vec<launch::LogLine> {
    launch::get_logs(&id)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFile {
    pub rel_path: String,
    pub size_bytes: u64,
    pub modified: i64,
}

#[tauri::command(async)]
pub fn list_log_files(state: S, id: String) -> AppResult<Vec<LogFile>> {
    let inst = instance::get(&state.db, &id)?;
    let game = state.paths.game_dir(&inst.dir_name);
    let mut out = Vec::new();
    for sub in ["logs", "crash-reports"] {
        if let Ok(rd) = std::fs::read_dir(game.join(sub)) {
            for e in rd.filter_map(|e| e.ok()) {
                let Ok(m) = e.metadata() else { continue };
                if !m.is_file() {
                    continue;
                }
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                out.push(LogFile {
                    rel_path: format!("{sub}/{}", e.file_name().to_string_lossy()),
                    size_bytes: m.len(),
                    modified,
                });
            }
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.modified));
    Ok(out)
}

#[tauri::command(async)]
pub fn read_log_file(state: S, id: String, rel_path: String) -> AppResult<String> {
    let inst = instance::get(&state.db, &id)?;
    let game = state.paths.game_dir(&inst.dir_name);
    if !(rel_path.starts_with("logs/") || rel_path.starts_with("crash-reports/")) {
        return Err(AppError::invalid("只能读取日志或崩溃报告"));
    }
    let p =
        crate::paths::safe_join(&game, &rel_path).ok_or_else(|| AppError::invalid("路径无效"))?;
    let bytes = if rel_path.ends_with(".gz") {
        return Err(AppError::invalid("压缩日志请在文件夹中查看"));
    } else {
        std::fs::read(&p)?
    };
    let text = String::from_utf8_lossy(&bytes);
    // cap at the last 2 MB
    let mut start = text.len().saturating_sub(2_000_000);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    Ok(crate::redact::redact_secrets(&text[start..]))
}

#[tauri::command]
pub fn analyze_log(text: String) -> Vec<launch::crash::Finding> {
    launch::crash::analyze(&text)
}

/// Export a redacted diagnostics bundle (logs + crash reports + summary).
#[tauri::command(async)]
pub fn export_diagnostics(state: S, id: String, dest: String) -> AppResult<String> {
    use std::io::Write;
    let inst = instance::get(&state.db, &id)?;
    let game = state.paths.game_dir(&inst.dir_name);
    let f = std::fs::File::create(&dest)?;
    let mut w = zip::ZipWriter::new(f);
    let o = zip::write::SimpleFileOptions::default();
    let summary = json!({
        "launcher": env!("CARGO_PKG_VERSION"),
        "instance": {"name": inst.name, "mcVersion": inst.mc_version, "loader": inst.loader, "loaderVersion": inst.loader_version, "optifine": inst.optifine},
        "os": crate::meta::mojang::Env::current().os, "osVersion": crate::meta::mojang::Env::current().os_version,
        "mods": std::fs::read_dir(game.join("mods")).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).collect::<Vec<_>>()).unwrap_or_default(),
    });
    w.start_file("summary.json", o)?;
    w.write_all(serde_json::to_string_pretty(&summary)?.as_bytes())?;
    for sub in ["logs", "crash-reports"] {
        if let Ok(rd) = std::fs::read_dir(game.join(sub)) {
            for e in rd.filter_map(|e| e.ok()) {
                let name = e.file_name().to_string_lossy().to_string();
                if !(name.ends_with(".log") || name.ends_with(".txt")) {
                    continue;
                }
                let text = std::fs::read_to_string(e.path()).unwrap_or_default();
                w.start_file(format!("{sub}/{name}"), o)?;
                w.write_all(crate::redact::redact(&text).as_bytes())?;
            }
        }
    }
    w.finish()?;
    Ok(dest)
}

// ------------------------------------------------------------------ worlds / backups

#[tauri::command(async)]
pub fn list_worlds(state: S, id: String) -> AppResult<Vec<backups::World>> {
    backups::list_worlds(&state.paths, &instance::get(&state.db, &id)?)
}

#[tauri::command(async)]
pub fn list_backups(state: S, id: String) -> AppResult<Vec<backups::Backup>> {
    backups::list_backups(&state.paths, &instance::get(&state.db, &id)?)
}

#[tauri::command]
pub async fn backup_world(state: S<'_>, id: String, world: String) -> AppResult<backups::Backup> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let inst = instance::get(&st.db, &id)?;
        let b = backups::backup_world(&st.paths, &inst, &world)?;
        backups::prune(&st.paths, &inst, &world, st.settings().max_backups.max(1))?;
        Ok(b)
    })
    .await
    .map_err(|e| AppError::new("internal", "备份失败").with_detail(e))?
}

#[tauri::command]
pub async fn restore_backup(state: S<'_>, id: String, file: String) -> AppResult<()> {
    state.ensure_not_running(&id)?;
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        backups::restore(&st.paths, &instance::get(&st.db, &id)?, &file)
    })
    .await
    .map_err(|e| AppError::new("internal", "恢复失败").with_detail(e))?
}

#[tauri::command(async)]
pub fn delete_backup(state: S, id: String, file: String) -> AppResult<()> {
    backups::delete_backup(&state.paths, &instance::get(&state.db, &id)?, &file)
}

// ------------------------------------------------------------------ servers

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub id: i64,
    pub instance_id: Option<String>,
    pub name: String,
    pub address: String,
}

#[tauri::command]
pub fn list_servers(state: S) -> AppResult<Vec<Server>> {
    let conn = state.db.conn();
    let mut st =
        conn.prepare("SELECT id,instance_id,name,address FROM servers ORDER BY created_at DESC")?;
    let v = st
        .query_map([], |r| {
            Ok(Server {
                id: r.get(0)?,
                instance_id: r.get(1)?,
                name: r.get(2)?,
                address: r.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

#[tauri::command]
pub fn add_server(
    state: S,
    name: String,
    address: String,
    instance_id: Option<String>,
) -> AppResult<()> {
    let address = address.trim();
    let re =
        regex::Regex::new(r"^(\[[0-9a-fA-F:]+\]|[A-Za-z0-9.\-_]+)(:\d{1,5})?$").expect("regex");
    if !re.is_match(address) {
        return Err(AppError::invalid(
            "服务器地址格式无效，例如 mc.example.com:25565",
        ));
    }
    let name = if name.trim().is_empty() {
        address.to_string()
    } else {
        name.trim().to_string()
    };
    state.db.conn().execute(
        "INSERT INTO servers(instance_id,name,address,created_at) VALUES(?1,?2,?3,?4)",
        rusqlite::params![instance_id, name, address, crate::db::now()],
    )?;
    Ok(())
}

#[tauri::command]
pub fn remove_server(state: S, id: i64) -> AppResult<()> {
    state
        .db
        .conn()
        .execute("DELETE FROM servers WHERE id=?1", [id])?;
    Ok(())
}

// ------------------------------------------------------------------ screenshots

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Screenshot {
    pub name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified: i64,
}

#[tauri::command(async)]
pub fn list_screenshots(state: S, id: String) -> AppResult<Vec<Screenshot>> {
    let inst = instance::get(&state.db, &id)?;
    let dir = state.paths.game_dir(&inst.dir_name).join("screenshots");
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            if !n.to_lowercase().ends_with(".png") {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let modified = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.push(Screenshot {
                name: n,
                path: e.path().to_string_lossy().into(),
                size_bytes: m.len(),
                modified,
            });
        }
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.modified));
    Ok(out)
}

#[tauri::command(async)]
pub fn delete_screenshot(state: S, id: String, name: String) -> AppResult<()> {
    let inst = instance::get(&state.db, &id)?;
    if name.contains('/') || name.contains('\\') {
        return Err(AppError::invalid("文件名无效"));
    }
    std::fs::remove_file(
        state
            .paths
            .game_dir(&inst.dir_name)
            .join("screenshots")
            .join(name),
    )?;
    Ok(())
}
