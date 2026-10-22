//! CubeLaunch backend. Core logic lives in plain modules (testable without Tauri);
//! `commands*` expose it to the UI.

pub mod archive;
pub mod auth;
pub mod backups;
pub mod commands;
pub mod commands_content;
pub mod content;
pub mod db;
pub mod download;
pub mod error;
pub mod install;
pub mod instance;
pub mod java;
pub mod jobs;
pub mod launch;
pub mod meta;
pub mod modpack;
pub mod net;
pub mod optifine;
pub mod paths;
pub mod redact;
pub mod reuse;
pub mod rt;
pub mod runners;
pub mod secrets;
pub mod settings;
pub mod state;
pub mod transfer;

use std::sync::Arc;
use tauri::Manager;

struct Redacting<W>(W);

impl<W: std::io::Write> std::io::Write for Redacting<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let s = String::from_utf8_lossy(buf);
        self.0.write_all(redact::redact(&s).as_bytes())?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

#[derive(Clone)]
struct RedactingWriter(tracing_appender::non_blocking::NonBlocking);

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for RedactingWriter {
    type Writer = Redacting<tracing_appender::non_blocking::NonBlocking>;
    fn make_writer(&'a self) -> Self::Writer {
        Redacting(self.0.clone())
    }
}

/// Logging to `<root>/logs/launcher.<date>.log` (daily rotation, 7 files, redacted).
pub fn init_logging(paths: &paths::Paths) -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let _ = std::fs::create_dir_all(paths.logs_dir());
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("launcher")
        .filename_suffix("log")
        .max_log_files(7)
        .build(paths.logs_dir())
        .ok()?;
    let (nb, guard) = tracing_appender::non_blocking(appender);
    let filter = tracing_subscriber::EnvFilter::try_from_env("CUBELAUNCH_LOG")
        .unwrap_or_else(|_| "info".into());
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(false)
        .with_writer(RedactingWriter(nb))
        .try_init();
    Some(guard)
}

/// Build the shared state, wire the job factory and restore persisted jobs.
pub fn bootstrap(paths: paths::Paths) -> error::AppResult<Arc<state::AppState>> {
    let st = state::AppState::init(paths)?;
    st.jobs.set_factory(runners::factory(Arc::downgrade(&st)));
    st.jobs.restore()?;
    // instances left "installing" by a crash are not installing any more
    st.db.conn().execute(
        "UPDATE instances SET install_state = CASE WHEN version_id IS NULL THEN 'pending' ELSE 'ready' END WHERE install_state='installing'",
        [],
    )?;
    Ok(st)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let paths = paths::Paths::resolve();
    let _ = std::fs::create_dir_all(paths.logs_dir());
    let _guard = init_logging(&paths);
    tracing::info!(
        "CubeLaunch {} starting, data dir {}",
        env!("CARGO_PKG_VERSION"),
        paths.root.display()
    );

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(move |app| {
            let st = bootstrap(paths.clone()).map_err(|e| e.to_string())?;
            let _ = st.app.set(app.handle().clone());
            // screenshots are served through the asset protocol, scoped to the data dir
            let _ = app
                .asset_protocol_scope()
                .allow_directory(&st.paths.root, true);
            let handle = app.handle().clone();
            let jobs = st.jobs.clone();
            tauri::async_runtime::spawn(async move {
                use tauri::Emitter;
                jobs.start_emitter(Arc::new(move |snaps| {
                    let _ = handle.emit("jobs://update", snaps);
                }));
            });
            app.manage(st);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::system_info,
            commands::get_settings,
            commands::save_settings,
            commands::reset_settings,
            commands::list_versions,
            commands::loader_versions,
            commands::list_instances,
            commands::get_instance,
            commands::create_instance,
            commands::update_instance,
            commands::set_instance_icon,
            commands::instance_icon_data,
            commands::copy_instance,
            commands::delete_preview,
            commands::delete_instance,
            commands::instance_path,
            commands::repair_instance,
            commands::change_loader,
            commands::list_jobs,
            commands::job_action,
            commands::clear_jobs,
            commands::list_java,
            commands::probe_java,
            commands::install_java,
            commands::memory_info,
            commands::memory_warnings,
            commands::list_accounts,
            commands::add_offline_account,
            commands::set_active_account,
            commands::remove_account,
            commands::refresh_account,
            commands::msa_login_start,
            commands::msa_login_cancel,
            commands::preflight,
            commands::launch_instance,
            commands::kill_game,
            commands::running_games,
            commands::game_logs,
            commands::list_log_files,
            commands::read_log_file,
            commands::analyze_log,
            commands::export_diagnostics,
            commands::list_worlds,
            commands::list_backups,
            commands::backup_world,
            commands::restore_backup,
            commands::delete_backup,
            commands::list_servers,
            commands::add_server,
            commands::remove_server,
            commands::list_screenshots,
            commands::delete_screenshot,
            commands_content::content_sources,
            commands_content::set_curseforge_key,
            commands_content::content_search,
            commands_content::content_project,
            commands_content::content_categories,
            commands_content::content_versions,
            commands_content::plan_install,
            commands_content::install_content,
            commands_content::list_content,
            commands_content::set_content_enabled,
            commands_content::remove_content,
            commands_content::identify_content,
            commands_content::check_updates,
            commands_content::content_history,
            commands_content::rollback_content,
            commands_content::shader_runtime,
            commands_content::check_integrity,
            commands_content::fix_dependencies,
            commands_content::import_files,
            commands_content::classify_file,
            commands_content::inspect_modpack,
            commands_content::import_modpack,
            commands_content::install_modrinth_modpack,
            commands_content::export_mrpack,
            commands_content::export_instance,
            commands_content::import_instance,
            commands_content::scan_launchers,
            commands_content::import_launcher_instance,
            commands_content::inspect_optifine,
            commands_content::install_optifine,
            commands_content::uninstall_optifine,
            commands_content::cache_stats,
            commands_content::clean_cache,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
