//! Process-wide application state shared by commands and background jobs.

use crate::db::Db;
use crate::download::Engine;
use crate::error::{AppError, AppResult};
use crate::java::JavaInstall;
use crate::jobs::JobManager;
use crate::paths::Paths;
use crate::settings::{self, GlobalSettings};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// A running game process.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGame {
    pub instance_id: String,
    pub pid: u32,
    pub started_at: i64,
}

pub struct AppState {
    pub paths: Paths,
    pub db: Arc<Db>,
    pub engine: Arc<Engine>,
    pub jobs: Arc<JobManager>,
    settings: RwLock<GlobalSettings>,
    pub running: Mutex<HashMap<String, RunningGame>>,
    /// Kill switches for running games, keyed by instance id.
    pub kill: Mutex<HashMap<String, tokio::sync::oneshot::Sender<()>>>,
    java_cache: Mutex<Option<Vec<JavaInstall>>>,
    pub app: OnceLock<tauri::AppHandle>,
}

impl AppState {
    pub fn init(paths: Paths) -> AppResult<Arc<Self>> {
        paths
            .ensure()
            .map_err(|e| AppError::new("io", "无法创建数据目录").with_detail(e))?;
        let db = Arc::new(Db::open(&paths.db_file())?);
        let s = settings::load(&db)?;
        crate::net::set_mirror_mode(&s.download.mirror);
        let engine = Arc::new(Engine::new(s.download.clone(), &s.proxy)?);
        let jobs = JobManager::new(engine.clone(), db.clone());
        crate::instance::cleanup_staging(&paths);
        Ok(Arc::new(Self {
            paths,
            db,
            engine,
            jobs,
            settings: RwLock::new(s),
            running: Mutex::new(HashMap::new()),
            kill: Mutex::new(HashMap::new()),
            java_cache: Mutex::new(None),
            app: OnceLock::new(),
        }))
    }

    pub fn settings(&self) -> GlobalSettings {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn save_settings(&self, s: GlobalSettings) -> AppResult<()> {
        settings::save(&self.db, &s)?;
        crate::net::set_mirror_mode(&s.download.mirror);
        self.engine.reconfigure(s.download.clone(), &s.proxy)?;
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = s;
        Ok(())
    }

    pub fn client(&self) -> reqwest::Client {
        self.engine.client()
    }

    pub fn is_running(&self, instance_id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(instance_id)
    }

    pub fn any_running(&self) -> bool {
        !self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
    }

    /// Guard for operations that modify an instance's files.
    pub fn ensure_not_running(&self, instance_id: &str) -> AppResult<()> {
        if self.is_running(instance_id) {
            return Err(AppError::new(
                "game_running",
                "游戏正在运行，请先退出游戏再进行此操作",
            ));
        }
        Ok(())
    }

    pub fn ensure_no_active_job(&self, instance_id: &str) -> AppResult<()> {
        if let Some(j) = self.jobs.active_for_instance(instance_id) {
            return Err(AppError::new(
                "busy",
                format!("该实例有正在进行的任务：{}", j.title),
            ));
        }
        Ok(())
    }

    /// Detected Java installations (cached; `refresh` re-scans).
    pub async fn java_list(&self, refresh: bool) -> Vec<JavaInstall> {
        if !refresh
            && let Some(v) = self
                .java_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
        {
            return v;
        }
        let paths = self.paths.clone();
        let v = tokio::task::spawn_blocking(move || crate::java::detect_all(&paths))
            .await
            .unwrap_or_default();
        *self.java_cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(v.clone());
        v
    }

    pub fn invalidate_java(&self) {
        *self.java_cache.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn emit<S: serde::Serialize + Clone>(&self, event: &str, payload: S) {
        if let Some(app) = self.app.get() {
            use tauri::Emitter;
            let _ = app.emit(event, payload);
        }
    }
}
