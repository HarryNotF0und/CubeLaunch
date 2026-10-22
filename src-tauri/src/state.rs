//! Process-wide application state shared by commands and background jobs.

use crate::db::Db;
use crate::download::Engine;
use crate::error::{AppError, AppResult};
use crate::java::JavaInstall;
use crate::jobs::JobManager;
use crate::paths::Paths;
use crate::settings::{self, GlobalSettings};
use std::collections::{HashMap, HashSet};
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
    instance_operations: Mutex<HashSet<String>>,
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
            instance_operations: Mutex::new(HashSet::new()),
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
        settings::validate(&s)?;
        let mut current = self.settings.write().unwrap_or_else(|e| e.into_inner());
        if current.download != s.download || current.proxy != s.proxy {
            self.engine.reconfigure(s.download.clone(), &s.proxy)?;
        }
        settings::save(&self.db, &s)?;
        if current.download.mirror != s.download.mirror {
            crate::net::set_mirror_mode(&s.download.mirror);
        }
        *current = s;
        Ok(())
    }

    pub fn client(&self) -> reqwest::Client {
        self.engine.client()
    }

    pub async fn blocking<T, F>(self: &Arc<Self>, f: F) -> AppResult<T>
    where
        T: Send + 'static,
        F: FnOnce(Arc<Self>) -> AppResult<T> + Send + 'static,
    {
        let state = self.clone();
        tokio::task::spawn_blocking(move || f(state))
            .await
            .map_err(|e| AppError::new("internal", "后台文件操作失败").with_detail(e))?
    }

    pub fn is_running(&self, instance_id: &str) -> bool {
        self.running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(instance_id)
    }

    pub fn any_running(&self) -> bool {
        !self
            .instance_operations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_empty()
            || !self
                .running
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    /// Guard for operations that modify an instance's files.
    pub fn ensure_not_running(&self, instance_id: &str) -> AppResult<()> {
        if self
            .instance_operations
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(instance_id)
            || self.is_running(instance_id)
        {
            return Err(AppError::new(
                "game_running",
                "游戏正在运行，请先退出游戏再进行此操作",
            ));
        }
        Ok(())
    }

    /// Reserve before the first await; dropping the guard also releases failed launches.
    pub fn begin_launch(&self, instance_id: &str) -> AppResult<InstanceGuard<'_>> {
        self.begin_instance_operation(instance_id)
    }

    /// Hold across background file operations so a launch cannot begin midway.
    pub fn begin_instance_operation(&self, instance_id: &str) -> AppResult<InstanceGuard<'_>> {
        let mut occupied = self
            .instance_operations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if occupied.contains(instance_id) || self.is_running(instance_id) {
            return Err(AppError::new(
                "busy",
                "该实例正在启动、运行或修改文件，请稍后再试",
            ));
        }
        occupied.insert(instance_id.to_string());
        Ok(InstanceGuard {
            state: self,
            instance_id: instance_id.to_string(),
            active: true,
        })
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

pub struct InstanceGuard<'a> {
    state: &'a AppState,
    instance_id: String,
    active: bool,
}

impl InstanceGuard<'_> {
    /// Publish a queued job and release the file-operation reservation under one
    /// lock. Its runner cannot observe our reservation and fail spuriously.
    pub fn handoff<T>(&mut self, enqueue: impl FnOnce() -> AppResult<T>) -> AppResult<T> {
        let mut occupied = self
            .state
            .instance_operations
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let result = enqueue();
        if result.is_ok() {
            occupied.remove(&self.instance_id);
            self.active = false;
        }
        result
    }
}

impl Drop for InstanceGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            self.state
                .instance_operations
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&self.instance_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_launch_reservations_have_one_winner_and_release() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(Paths::new(temp.path())).unwrap();
        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let mut tasks = Vec::new();
        for _ in 0..8 {
            let state = state.clone();
            let barrier = barrier.clone();
            tasks.push(tokio::spawn(async move {
                let guard = state.begin_launch("instance");
                barrier.wait().await;
                guard.is_ok()
            }));
        }
        let mut winners = 0;
        for task in tasks {
            winners += usize::from(task.await.unwrap());
        }
        assert_eq!(winners, 1);
        let guard = state.begin_launch("instance").unwrap();
        assert!(state.any_running());
        assert!(state.ensure_not_running("instance").is_err());
        assert!(state.ensure_not_running("other").is_ok());
        drop(guard);
        assert!(!state.any_running());
    }

    #[tokio::test]
    async fn saving_selection_or_download_options_reuses_http_connections() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(Paths::new(temp.path())).unwrap();
        let mut settings = state.settings();
        settings.proxy.mode = "none".into();
        state.save_settings(settings.clone()).unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let connections = Arc::new(AtomicUsize::new(0));
        let counter = connections.clone();
        let server = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                counter.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut socket = tokio::io::BufReader::new(socket);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        if socket.read_line(&mut line).await.unwrap_or(0) == 0 {
                            break;
                        }
                        if line == "\r\n"
                            && socket
                                .get_mut()
                                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK")
                                .await
                                .is_err()
                        {
                            break;
                        }
                    }
                });
            }
        });
        for step in 0..3 {
            state
                .client()
                .get(&url)
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap();
            settings.selected_instance = Some(format!("instance-{step}"));
            if step == 1 {
                settings.download.concurrency += 1;
            }
            state.save_settings(settings.clone()).unwrap();
        }
        assert_eq!(connections.load(Ordering::SeqCst), 1);
        server.abort();
    }

    #[tokio::test]
    async fn handoff_keeps_failed_operations_reserved_and_does_not_release_new_owner() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(Paths::new(temp.path())).unwrap();
        let mut guard = state.begin_instance_operation("instance").unwrap();
        assert!(
            guard
                .handoff(|| Err::<(), _>(AppError::invalid("enqueue failed")))
                .is_err()
        );
        assert!(state.begin_launch("instance").is_err());
        guard.handoff(|| Ok(())).unwrap();
        let _next = state.begin_instance_operation("instance").unwrap();
        drop(guard);
        assert!(state.begin_launch("instance").is_err());
    }

    #[tokio::test]
    async fn failed_launch_releases_reservation() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(Paths::new(temp.path())).unwrap();
        assert!(
            crate::launch::launch(state.clone(), "missing", None)
                .await
                .is_err()
        );
        assert!(state.begin_launch("missing").is_ok());
    }
}
