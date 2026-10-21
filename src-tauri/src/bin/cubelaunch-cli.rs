//! Developer CLI that drives the same core code as the app, for real end-to-end
//! verification without the UI. Uses `CUBELAUNCH_HOME` as data dir if set.
//!
//! ```text
//! cubelaunch-cli list
//! cubelaunch-cli create <name> <mc> [loader] [loader_version]   (waits for install)
//! cubelaunch-cli repair <instance_id>
//! cubelaunch-cli offline <name>
//! cubelaunch-cli args <instance_id>                  (print final launch command)
//! cubelaunch-cli launch <instance_id> [seconds]      (launch, wait for the game window, then stop)
//! cubelaunch-cli mod <instance_id> <modrinth-slug>   (resolve + install with deps)
//! cubelaunch-cli content <instance_id> <kind>
//! cubelaunch-cli set-memory <instance_id> <max_mb> [min_mb]
//! cubelaunch-cli java
//! ```

use cubelaunch_lib::{auth, commands, content, instance, jobs::JobState, launch, paths::Paths};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn die(e: impl std::fmt::Display) -> ! {
    eprintln!("error: {e}");
    std::process::exit(1)
}

async fn wait_job(st: &Arc<cubelaunch_lib::state::AppState>, id: &str) -> JobState {
    let t = Instant::now();
    let mut last = String::new();
    loop {
        let snap = st.jobs.snapshots().into_iter().find(|j| j.id == id).expect("job");
        let line = format!(
            "[{:>4}s] {:?} {} {}/{} files {:.1}/{:.1} MB",
            t.elapsed().as_secs(),
            snap.state,
            snap.phase,
            snap.done_files,
            snap.total_files,
            snap.done_bytes as f64 / 1e6,
            snap.total_bytes as f64 / 1e6
        );
        if line != last {
            println!("{line}");
            last = line;
        }
        if !snap.state.is_active() {
            if let Some(e) = snap.error {
                println!("job error: {} | {}", e.message, e.detail.unwrap_or_default());
            }
            println!("job finished in {:.1}s", t.elapsed().as_secs_f64());
            return snap.state;
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
    }
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = Paths::resolve();
    let _g = cubelaunch_lib::init_logging(&paths);
    let st = cubelaunch_lib::bootstrap(paths).unwrap_or_else(|e| die(e));
    let a = |i: usize| args.get(i).cloned().unwrap_or_else(|| die("missing argument"));
    match args.first().map(String::as_str) {
        Some("list") => {
            for i in instance::list(&st.db).unwrap() {
                println!("{}  {:<24} {} {} {:?} [{}] dir={}", i.id, i.name, i.mc_version, i.loader, i.loader_version, i.install_state, i.dir_name);
            }
        }
        Some("create") => {
            let n = instance::NewInstance {
                name: a(1),
                mc_version: a(2),
                loader: args.get(3).cloned().unwrap_or("vanilla".into()),
                loader_version: args.get(4).cloned(),
                group: None,
                icon: None,
            };
            let inst = instance::create(&st.db, &st.paths, &n).unwrap_or_else(|e| die(e));
            println!("created {}", inst.id);
            let job = commands::submit_install(&st, &inst, false).unwrap_or_else(|e| die(e));
            let s = wait_job(&st, &job).await;
            println!("state: {:?}, instance: {:?}", s, instance::get(&st.db, &inst.id).unwrap().install_state);
        }
        Some("repair") => {
            let inst = instance::get(&st.db, &a(1)).unwrap_or_else(|e| die(e));
            let job = commands::submit_install(&st, &inst, true).unwrap_or_else(|e| die(e));
            wait_job(&st, &job).await;
        }
        Some("offline") => {
            let acc = auth::add_offline(&st.db, &a(1)).unwrap_or_else(|e| die(e));
            auth::set_active(&st.db, &acc.id).unwrap();
            println!("offline account {} uuid {}", acc.username, acc.uuid);
        }
        Some("set-memory") => {
            let mut inst = instance::get(&st.db, &a(1)).unwrap_or_else(|e| die(e));
            inst.settings.memory = Some(cubelaunch_lib::settings::MemorySettings { max_mb: a(2).parse().unwrap(), min_mb: args.get(3).and_then(|s| s.parse().ok()) });
            instance::update(&st.db, &inst.id, &instance::InstancePatch { settings: Some(inst.settings), ..Default::default() }).unwrap_or_else(|e| die(e));
            println!("ok");
        }
        Some("args") => {
            let (r, p) = launch::preflight(&st, &a(1), None).await.unwrap_or_else(|e| die(e));
            println!("problems: {:?}\nwarnings: {:?}\njava: {:?}\nmemory: {} / {:?}", r.problems, r.warnings, r.java.as_ref().map(|j| &j.path), r.max_mb, r.min_mb);
            if let Some(p) = p {
                let spec = launch::args::LaunchSpec {
                    version: p.version,
                    paths: st.paths.clone(),
                    instance_dir_name: p.inst.dir_name,
                    java_path: p.java.path.into(),
                    auth: launch::args::AuthInfo { name: "<player>".into(), uuid: "<uuid>".into(), access_token: "<token>".into(), xuid: String::new(), user_type: "legacy".into() },
                    max_mb: p.max_mb,
                    min_mb: p.min_mb,
                    width: p.eff.window.width,
                    height: p.eff.window.height,
                    fullscreen: false,
                    jvm_args: launch::args::split_args(&p.eff.jvm_args).unwrap(),
                    game_args: vec![],
                    join_server: None,
                    env: cubelaunch_lib::meta::mojang::Env::current(),
                };
                let c = launch::args::build(&spec).unwrap();
                println!("{}", c.program.display());
                for x in c.args {
                    println!("  {}", if x.len() > 300 { format!("{}…({} chars)", &x[..120], x.len()) } else { x });
                }
            }
        }
        Some("launch") => {
            let id = a(1);
            let secs: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(120);
            let t = Instant::now();
            let rg = launch::launch(st.clone(), &id, None).await.unwrap_or_else(|e| die(e));
            println!("started pid {} after {:.1}s", rg.pid, t.elapsed().as_secs_f64());
            // Signs the client reached the main menu / finished loading resources.
            let markers = ["Sound engine started", "Created:", "OpenAL initialized", "Loaded "];
            let mut seen = 0usize;
            let mut ok = false;
            while t.elapsed() < Duration::from_secs(secs) && st.is_running(&id) {
                let logs = launch::get_logs(&id);
                for l in logs.iter().skip(seen) {
                    if l.level != "INFO" || l.text.contains("Exception") {
                        println!("  [{}] {}", l.level, l.text.chars().take(220).collect::<String>());
                    }
                    if l.text.contains("Sound engine started") {
                        ok = true;
                    }
                }
                seen = logs.len();
                if ok {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let logs = launch::get_logs(&id);
            println!("--- {} log lines; last 12:", logs.len());
            for l in logs.iter().rev().take(12).rev() {
                println!("  {}", l.text.chars().take(200).collect::<String>());
            }
            let reached = logs.iter().any(|l| markers.iter().any(|m| l.text.contains(m)));
            println!("RESULT: running={} sound_engine={} markers={} elapsed={:.1}s", st.is_running(&id), ok, reached, t.elapsed().as_secs_f64());
            if st.is_running(&id) {
                tokio::time::sleep(Duration::from_secs(3)).await;
                launch::kill(&st, &id).ok();
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
        }
        Some("mod") => {
            let inst = instance::get(&st.db, &a(1)).unwrap_or_else(|e| die(e));
            let kind = args.get(3).cloned().unwrap_or("mod".into());
            let mr = content::modrinth::Modrinth::new(st.client());
            let sl = if kind == "shader" { content::install::shader_runtime(&st, &inst).await.unwrap().shader_loaders } else { vec![] };
            let filter = content::filter_for(&kind, &inst, &sl).unwrap_or_else(|e| die(e));
            let installed: Vec<content::resolver::InstalledRef> = content::local::scan(&st.db, &st.paths, &inst, "mod")
                .unwrap()
                .into_iter()
                .filter_map(|r| r.project_id.map(|p| content::resolver::InstalledRef { project_id: p, file_name: r.file_name, version_id: r.version_id }))
                .collect();
            let plan = content::resolver::plan(&mr, &installed, &filter, content::resolver::Request { project_id: a(2), version_id: None, kind: kind.clone() }, true)
                .await
                .unwrap_or_else(|e| die(e));
            for i in &plan.items {
                println!("  + {} {} ({}) reason={}", i.title, i.version.version_number, i.version.primary_file().map(|f| f.file_name.clone()).unwrap_or_default(), i.reason);
            }
            println!("  optional: {:?}\n  warnings: {:?}\n  conflicts: {:?}\n  unresolved: {:?}", plan.optional.iter().map(|o| &o.title).collect::<Vec<_>>(), plan.warnings, plan.conflicts, plan.unresolved);
            let items: Vec<content::install::JobItem> = plan
                .items
                .into_iter()
                .map(|i| content::install::JobItem {
                    source: "modrinth".into(),
                    project_id: i.project_id,
                    version_id: i.version.id,
                    kind: i.kind,
                    title: i.title,
                    dependency_of: None,
                    client_side: Some(i.client_side),
                })
                .collect();
            let job = st.jobs.submit("install_content", "cli install", Some(&inst.id), serde_json::json!({"instanceId": inst.id, "items": items})).unwrap();
            wait_job(&st, &job).await;
        }
        Some("content") => {
            let inst = instance::get(&st.db, &a(1)).unwrap_or_else(|e| die(e));
            for r in content::local::scan(&st.db, &st.paths, &inst, &a(2)).unwrap() {
                println!("  {} [{}] {} {:?} {:?}", r.file_name, r.source, if r.enabled { "on" } else { "off" }, r.title, r.version_number);
            }
            println!("  folder: {}", content::local::folder(&st.paths, &inst, &a(2)).unwrap().display());
        }
        Some("java") => {
            for j in st.java_list(true).await {
                println!("  {} {} {} {} ({})", j.major, j.version, j.arch, j.path, j.source);
            }
        }
        _ => println!("see source header for usage"),
    }
}
