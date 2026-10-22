//! Background job system. A job is a named unit of work (install a version, install
//! mods, download Java, ...) built from `(kind, params)` by a factory, so it can be
//! retried, or resumed after an app restart, from what is persisted in SQLite.
//! Jobs run off the UI thread; the UI receives throttled progress snapshots.

use crate::db::{Db, now};
use crate::download::{Control, Engine, FileSpec, Progress};
use crate::error::{AppError, AppResult};
use futures_util::future::BoxFuture;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio_util::sync::CancellationToken;

/// A persisted job row: id, kind, title, params, state, error, instance_id, created_at, updated_at.
type JobRow = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    i64,
    i64,
);

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Downloading,
    Installing,
    Paused,
    Done,
    Failed,
    Cancelled,
}

impl JobState {
    fn as_str(&self) -> &'static str {
        match self {
            JobState::Queued => "queued",
            JobState::Downloading => "downloading",
            JobState::Installing => "installing",
            JobState::Paused => "paused",
            JobState::Done => "done",
            JobState::Failed => "failed",
            JobState::Cancelled => "cancelled",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "queued" => JobState::Queued,
            "downloading" => JobState::Downloading,
            "installing" => JobState::Installing,
            "paused" => JobState::Paused,
            "done" => JobState::Done,
            "cancelled" => JobState::Cancelled,
            _ => JobState::Failed,
        }
    }
    pub fn is_active(&self) -> bool {
        matches!(
            self,
            JobState::Queued | JobState::Downloading | JobState::Installing | JobState::Paused
        )
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobSnapshot {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub instance_id: Option<String>,
    pub state: JobState,
    pub phase: String,
    pub total_bytes: u64,
    pub done_bytes: u64,
    pub total_files: u64,
    pub done_files: u64,
    pub speed: u64,
    pub eta_secs: Option<u64>,
    pub error: Option<AppError>,
    pub created_at: i64,
    pub updated_at: i64,
}

pub struct Job {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub instance_id: Option<String>,
    pub params: serde_json::Value,
    state: Mutex<JobState>,
    phase: Mutex<String>,
    error: Mutex<Option<AppError>>,
    pub progress: Arc<Progress>,
    cancel: Mutex<CancellationToken>,
    pause_tx: watch::Sender<bool>,
    speed: Mutex<(u64, f64)>,
    /// Set once the runner holds a job slot (distinguishes queued from running).
    started: AtomicBool,
    /// The job slot while running. Released when a running job is paused and
    /// re-acquired before it continues, so paused jobs never block other tasks.
    permit: Mutex<Option<OwnedSemaphorePermit>>,
    /// A resume is waiting for a free slot.
    resuming: AtomicBool,
    created_at: i64,
    updated_at: Mutex<i64>,
}

impl Job {
    pub fn state(&self) -> JobState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn control(&self) -> Control {
        Control {
            cancel: self
                .cancel
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            paused: self.pause_tx.subscribe(),
        }
    }
    fn snapshot(&self) -> JobSnapshot {
        let total = self.progress.total_bytes.load(Ordering::Relaxed);
        let done = self.progress.done_bytes.load(Ordering::Relaxed);
        let speed = self.speed.lock().unwrap_or_else(|e| e.into_inner()).1 as u64;
        let state = self.state();
        JobSnapshot {
            id: self.id.clone(),
            kind: self.kind.clone(),
            title: self.title.clone(),
            instance_id: self.instance_id.clone(),
            state,
            phase: self.phase.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            total_bytes: total,
            done_bytes: done.min(total.max(done)),
            total_files: self.progress.total_files.load(Ordering::Relaxed),
            done_files: self.progress.done_files.load(Ordering::Relaxed),
            speed,
            eta_secs: if state == JobState::Downloading && speed > 0 && total > done {
                Some((total - done) / speed)
            } else {
                None
            },
            error: self.error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            created_at: self.created_at,
            updated_at: *self.updated_at.lock().unwrap_or_else(|e| e.into_inner()),
        }
    }
}

/// Handle passed to job runners.
pub struct JobCtx {
    pub job: Arc<Job>,
    engine: Arc<Engine>,
    mgr: Arc<JobManager>,
}

impl JobCtx {
    pub fn control(&self) -> Control {
        self.job.control()
    }
    pub fn check(&self) -> AppResult<()> {
        self.control().check()
    }
    fn paused(&self) -> bool {
        *self.job.pause_tx.borrow()
    }
    pub async fn download(&self, files: Vec<FileSpec>) -> AppResult<()> {
        // A job paused between steps must keep showing "paused" (with its resume
        // button) while the engine waits, instead of looking like a stalled download.
        if !self.paused() {
            self.mgr.set_state(&self.job, JobState::Downloading, None);
        }
        self.engine
            .download_all(files, &self.job.progress, &self.control())
            .await
    }
    pub fn phase(&self, text: impl Into<String>) {
        *self.job.phase.lock().unwrap_or_else(|e| e.into_inner()) = text.into();
        self.mgr.dirty.store(true, Ordering::Relaxed);
    }
    pub fn installing(&self, text: impl Into<String>) {
        self.phase(text);
        if !self.paused() {
            self.mgr.set_state(&self.job, JobState::Installing, None);
        }
    }
    pub fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }
}

pub type Runner = Box<dyn FnOnce(Arc<JobCtx>) -> BoxFuture<'static, AppResult<()>> + Send>;
pub type Factory = Arc<dyn Fn(&str, &serde_json::Value) -> AppResult<Runner> + Send + Sync>;
pub type Sink = Arc<dyn Fn(&[JobSnapshot]) + Send + Sync>;

pub struct JobManager {
    jobs: Mutex<Vec<Arc<Job>>>,
    engine: Arc<Engine>,
    db: Arc<Db>,
    slots: Arc<Semaphore>,
    factory: OnceLock<Factory>,
    sink: OnceLock<Sink>,
    dirty: AtomicBool,
}

const MAX_PARALLEL_JOBS: usize = 3;
const HISTORY: usize = 60;

impl JobManager {
    pub fn new(engine: Arc<Engine>, db: Arc<Db>) -> Arc<Self> {
        Arc::new(Self {
            jobs: Mutex::new(Vec::new()),
            engine,
            db,
            slots: Arc::new(Semaphore::new(MAX_PARALLEL_JOBS)),
            factory: OnceLock::new(),
            sink: OnceLock::new(),
            dirty: AtomicBool::new(false),
        })
    }

    pub fn set_factory(&self, f: Factory) {
        let _ = self.factory.set(f);
    }

    /// Start the periodic progress emitter.
    pub fn start_emitter(self: &Arc<Self>, sink: Sink) {
        let _ = self.sink.set(sink);
        let me = Arc::downgrade(self);
        crate::rt::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_millis(400));
            loop {
                tick.tick().await;
                let Some(m) = me.upgrade() else { break };
                let active = m.update_speeds();
                if active || m.dirty.swap(false, Ordering::Relaxed) {
                    m.emit();
                }
            }
        });
    }

    fn update_speeds(&self) -> bool {
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        let mut any = false;
        for j in jobs.iter() {
            let st = j.state();
            let done = j.progress.done_bytes.load(Ordering::Relaxed);
            let mut sp = j.speed.lock().unwrap_or_else(|e| e.into_inner());
            if st == JobState::Downloading {
                any = true;
                let delta = done.saturating_sub(sp.0) as f64 / 0.4;
                sp.1 = if sp.1 == 0.0 {
                    delta
                } else {
                    sp.1 * 0.7 + delta * 0.3
                };
            } else {
                sp.1 = 0.0;
                // Queued/paused jobs only change through set_state (which emits);
                // polling them would re-send every snapshot 2.5×/s while idle.
                if st == JobState::Installing {
                    any = true;
                }
            }
            sp.0 = done;
        }
        any
    }

    fn emit(&self) {
        if let Some(sink) = self.sink.get() {
            sink(&self.snapshots());
        }
    }

    pub fn snapshots(&self) -> Vec<JobSnapshot> {
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.iter().rev().map(|j| j.snapshot()).collect()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Job>> {
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|j| j.id == id)
            .cloned()
    }

    /// Active job for an instance, used to block conflicting operations.
    pub fn active_for_instance(&self, instance_id: &str) -> Option<JobSnapshot> {
        let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.iter()
            .find(|j| j.instance_id.as_deref() == Some(instance_id) && j.state().is_active())
            .map(|j| j.snapshot())
    }

    fn set_state(&self, job: &Arc<Job>, st: JobState, err: Option<AppError>) {
        {
            let mut s = job.state.lock().unwrap_or_else(|e| e.into_inner());
            if *s == st && err.is_none() {
                return;
            }
            *s = st;
        }
        if err.is_some() || !st.is_active() {
            *job.error.lock().unwrap_or_else(|e| e.into_inner()) = err.clone();
        }
        let t = now();
        *job.updated_at.lock().unwrap_or_else(|e| e.into_inner()) = t;
        let err_json = err.as_ref().and_then(|e| serde_json::to_string(e).ok());
        if let Err(e) = self.db.conn().execute(
            "UPDATE jobs SET state=?2, error=?3, updated_at=?4 WHERE id=?1",
            rusqlite::params![job.id, st.as_str(), err_json, t],
        ) {
            tracing::warn!("persist job state failed: {e}");
        }
        self.dirty.store(true, Ordering::Relaxed);
        self.emit();
    }

    /// Submit a new job. If an active job with the same kind and params exists, its
    /// id is returned instead (duplicate task merging).
    pub fn submit(
        self: &Arc<Self>,
        kind: &str,
        title: &str,
        instance_id: Option<&str>,
        params: serde_json::Value,
    ) -> AppResult<String> {
        {
            let jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(j) = jobs
                .iter()
                .find(|j| j.kind == kind && j.params == params && j.state().is_active())
            {
                return Ok(j.id.clone());
            }
        }
        let runner = self.build_runner(kind, &params)?;
        let id = uuid::Uuid::new_v4().to_string();
        let t = now();
        self.db.conn().execute(
            "INSERT INTO jobs(id,kind,title,params,state,instance_id,created_at,updated_at) VALUES(?1,?2,?3,?4,'queued',?5,?6,?6)",
            rusqlite::params![id, kind, title, params.to_string(), instance_id, t],
        )?;
        let job = self.make_job(
            id.clone(),
            kind,
            title,
            instance_id.map(String::from),
            params,
            JobState::Queued,
            t,
        );
        self.push(job.clone());
        self.run(job, runner);
        Ok(id)
    }

    fn build_runner(&self, kind: &str, params: &serde_json::Value) -> AppResult<Runner> {
        let f = self
            .factory
            .get()
            .ok_or_else(|| AppError::new("internal", "任务系统尚未就绪"))?;
        f(kind, params)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_job(
        &self,
        id: String,
        kind: &str,
        title: &str,
        instance_id: Option<String>,
        params: serde_json::Value,
        state: JobState,
        created_at: i64,
    ) -> Arc<Job> {
        let (pause_tx, _) = watch::channel(false);
        Arc::new(Job {
            id,
            kind: kind.into(),
            title: title.into(),
            instance_id,
            params,
            state: Mutex::new(state),
            phase: Mutex::new(String::new()),
            error: Mutex::new(None),
            progress: Arc::new(Progress::default()),
            cancel: Mutex::new(CancellationToken::new()),
            pause_tx,
            speed: Mutex::new((0, 0.0)),
            started: AtomicBool::new(false),
            permit: Mutex::new(None),
            resuming: AtomicBool::new(false),
            created_at,
            updated_at: Mutex::new(created_at),
        })
    }

    fn push(&self, job: Arc<Job>) {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.push(job);
        // trim finished history
        if jobs.len() > HISTORY {
            let excess = jobs.len() - HISTORY;
            let mut removed = 0;
            jobs.retain(|j| {
                if removed < excess && !j.state().is_active() {
                    removed += 1;
                    false
                } else {
                    true
                }
            });
        }
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn run(self: &Arc<Self>, job: Arc<Job>, runner: Runner) {
        let me = self.clone();
        crate::rt::spawn(async move {
            let ctl = job.control();
            // Wait for a job slot. A job paused while queued must not hold a slot,
            // otherwise a few paused jobs block every other task.
            let permit = loop {
                if ctl.wait_unpaused().await.is_err() {
                    me.set_state(&job, JobState::Cancelled, None);
                    return;
                }
                let p = tokio::select! {
                    p = me.slots.clone().acquire_owned() => p.ok(),
                    _ = ctl.cancel.cancelled() => None,
                };
                let Some(p) = p else {
                    me.set_state(&job, JobState::Cancelled, None);
                    return;
                };
                if !*ctl.paused.borrow() {
                    break p;
                }
                drop(p); // paused while waiting: give the slot back
            };
            *job.permit.lock().unwrap_or_else(|e| e.into_inner()) = Some(permit);
            job.started.store(true, Ordering::Relaxed);
            me.set_state(&job, JobState::Downloading, None);
            let ctx = Arc::new(JobCtx {
                job: job.clone(),
                engine: me.engine.clone(),
                mgr: me.clone(),
            });
            let r = runner(ctx).await;
            job.permit.lock().unwrap_or_else(|e| e.into_inner()).take();
            match r {
                Ok(()) => {
                    *job.phase.lock().unwrap_or_else(|e| e.into_inner()) = String::new();
                    me.set_state(&job, JobState::Done, None)
                }
                Err(e) if e.is_cancelled() => me.set_state(&job, JobState::Cancelled, None),
                Err(e) => {
                    tracing::warn!("job {} ({}) failed: {}", job.title, job.kind, e);
                    me.set_state(&job, JobState::Failed, Some(e))
                }
            }
        });
    }

    pub fn pause(&self, id: &str) -> AppResult<()> {
        let job = self
            .get(id)
            .ok_or_else(|| AppError::not_found("任务不存在"))?;
        if matches!(job.state(), JobState::Queued | JobState::Downloading) {
            job.pause_tx.send_replace(true);
            // free the slot for other tasks while this one is paused
            job.permit.lock().unwrap_or_else(|e| e.into_inner()).take();
            self.set_state(&job, JobState::Paused, None);
            Ok(())
        } else {
            Err(AppError::invalid("当前阶段无法暂停（仅下载阶段可暂停）"))
        }
    }

    pub fn resume(self: &Arc<Self>, id: &str) -> AppResult<()> {
        let job = self
            .get(id)
            .ok_or_else(|| AppError::not_found("任务不存在"))?;
        match job.state() {
            JobState::Paused => {
                // A job restored after restart has no running task yet.
                if *job.pause_tx.borrow() {
                    if !job.started.load(Ordering::Relaxed) {
                        // still queued: the run loop acquires the slot itself
                        job.pause_tx.send_replace(false);
                        self.set_state(&job, JobState::Queued, None);
                    } else if !job.resuming.swap(true, Ordering::SeqCst) {
                        // started: get a slot back before the runner may continue
                        self.set_state(&job, JobState::Queued, None);
                        self.reacquire_and_unpause(job);
                    }
                } else {
                    let runner = self.build_runner(&job.kind, &job.params)?;
                    self.set_state(&job, JobState::Queued, None);
                    self.run(job, runner);
                }
                Ok(())
            }
            _ => Err(AppError::invalid("任务未处于暂停状态")),
        }
    }

    fn reacquire_and_unpause(self: &Arc<Self>, job: Arc<Job>) {
        let me = self.clone();
        crate::rt::spawn(async move {
            let cancel = job.control().cancel;
            let permit = tokio::select! {
                p = me.slots.clone().acquire_owned() => p.ok(),
                _ = cancel.cancelled() => None,
            };
            job.resuming.store(false, Ordering::SeqCst);
            let Some(permit) = permit else { return };
            // paused or cancelled again while waiting: give the slot back
            if job.state() != JobState::Queued || cancel.is_cancelled() {
                return;
            }
            *job.permit.lock().unwrap_or_else(|e| e.into_inner()) = Some(permit);
            job.pause_tx.send_replace(false);
            me.set_state(&job, JobState::Downloading, None);
        });
    }

    pub fn cancel(&self, id: &str) -> AppResult<()> {
        let job = self
            .get(id)
            .ok_or_else(|| AppError::not_found("任务不存在"))?;
        let st = job.state();
        if !st.is_active() {
            return Ok(());
        }
        job.cancel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cancel();
        // restored-but-not-running paused jobs have no task to observe the token
        if st == JobState::Paused && !*job.pause_tx.borrow() {
            self.set_state(&job, JobState::Cancelled, None);
        }
        job.pause_tx.send_replace(false);
        Ok(())
    }

    /// Re-run a failed or cancelled job with the same parameters.
    pub fn retry(self: &Arc<Self>, id: &str) -> AppResult<String> {
        let job = self
            .get(id)
            .ok_or_else(|| AppError::not_found("任务不存在"))?;
        if job.state().is_active() {
            return Err(AppError::invalid("任务仍在进行中"));
        }
        let (kind, title, inst, params) = (
            job.kind.clone(),
            job.title.clone(),
            job.instance_id.clone(),
            job.params.clone(),
        );
        self.remove(id)?;
        self.submit(&kind, &title, inst.as_deref(), params)
    }

    pub fn remove(&self, id: &str) -> AppResult<()> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.retain(|j| j.id != id || j.state().is_active());
        self.db.conn().execute("DELETE FROM jobs WHERE id=?1 AND state NOT IN ('queued','downloading','installing','paused')", [id])?;
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn clear_finished(&self) -> AppResult<()> {
        let mut jobs = self.jobs.lock().unwrap_or_else(|e| e.into_inner());
        jobs.retain(|j| j.state().is_active());
        self.db.conn().execute(
            "DELETE FROM jobs WHERE state IN ('done','failed','cancelled')",
            [],
        )?;
        self.dirty.store(true, Ordering::Relaxed);
        Ok(())
    }

    /// Load persisted jobs after startup. Jobs that were running when the app quit
    /// come back as paused so the user can resume them (part files are kept).
    pub fn restore(&self) -> AppResult<()> {
        let rows: Vec<JobRow> = {
            let conn = self.db.conn();
            let mut st = conn.prepare(
                "SELECT id,kind,title,params,state,error,instance_id,created_at,updated_at FROM jobs ORDER BY created_at DESC LIMIT ?1",
            )?;
            let it = st.query_map([HISTORY as i64], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                ))
            })?;
            it.collect::<Result<_, _>>()?
        };
        let mut restored = Vec::new();
        for (id, kind, title, params, state, error, inst, created, updated) in
            rows.into_iter().rev()
        {
            let mut st = JobState::parse(&state);
            if st.is_active() {
                st = JobState::Paused;
                self.db
                    .conn()
                    .execute("UPDATE jobs SET state='paused' WHERE id=?1", [&id])?;
            }
            let params = serde_json::from_str(&params).unwrap_or(serde_json::Value::Null);
            let job = self.make_job(id, &kind, &title, inst, params, st, created);
            *job.updated_at.lock().unwrap_or_else(|e| e.into_inner()) = updated;
            if st == JobState::Paused {
                *job.phase.lock().unwrap_or_else(|e| e.into_inner()) = "上次未完成，可继续".into();
            }
            if let Some(e) = error.and_then(|e| serde_json::from_str::<AppError>(&e).ok()) {
                *job.error.lock().unwrap_or_else(|e2| e2.into_inner()) = Some(e);
            }
            restored.push(job);
        }
        self.jobs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(restored);
        Ok(())
    }
}

impl<'de> serde::Deserialize<'de> for AppError {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(serde::Deserialize)]
        struct E {
            code: String,
            message: String,
            detail: Option<String>,
        }
        let e = E::deserialize(d)?;
        Ok(AppError {
            code: e.code,
            message: e.message,
            detail: e.detail,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::tests::{Mode, engine, serve};

    fn mgr() -> Arc<JobManager> {
        let db = Arc::new(Db::open_in_memory().unwrap());
        let m = JobManager::new(Arc::new(engine()), db);
        m.set_factory(Arc::new(
            |kind: &str, params: &serde_json::Value| -> AppResult<Runner> {
                let kind = kind.to_string();
                let params = params.clone();
                Ok(Box::new(
                    move |ctx: Arc<JobCtx>| -> BoxFuture<'static, AppResult<()>> {
                        Box::pin(async move {
                            match kind.as_str() {
                                "fail" => Err(AppError::new("x", "boom")),
                                // holds its slot until cancelled
                                "block" => {
                                    ctx.control().cancel.cancelled().await;
                                    Err(AppError::cancelled())
                                }
                                "dl" => {
                                    let url = params["url"].as_str().unwrap().to_string();
                                    let dest = params["dest"].as_str().unwrap().to_string();
                                    ctx.download(vec![FileSpec::new(url, dest)]).await?;
                                    ctx.installing("post");
                                    Ok(())
                                }
                                _ => Ok(()),
                            }
                        })
                    },
                ))
            },
        ));
        m
    }

    async fn wait_state(m: &Arc<JobManager>, id: &str, want: JobState) {
        for _ in 0..200 {
            if m.get(id).unwrap().state() == want {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("job {id} never reached {want:?}");
    }

    #[tokio::test]
    async fn paused_queued_job_does_not_hold_a_slot() {
        let m = mgr();
        let blockers: Vec<String> = (0..MAX_PARALLEL_JOBS)
            .map(|i| {
                m.submit("block", "b", None, serde_json::json!({ "i": i }))
                    .unwrap()
            })
            .collect();
        for b in &blockers {
            wait_state(&m, b, JobState::Downloading).await;
        }
        // queued behind the blockers, then paused
        let paused = m
            .submit("block", "p", None, serde_json::json!({ "p": 1 }))
            .unwrap();
        m.pause(&paused).unwrap();
        let next = m
            .submit("noop", "n", None, serde_json::json!({ "n": 1 }))
            .unwrap();
        // free exactly one slot: the paused job must not take it
        m.cancel(&blockers[0]).unwrap();
        assert_eq!(wait_done(&m, &next).await, JobState::Done);
        assert_eq!(m.get(&paused).unwrap().state(), JobState::Paused);
        // resuming a job that never started reports "queued", not "downloading"
        m.cancel(&blockers[1]).unwrap();
        m.resume(&paused).unwrap();
        let st = m.get(&paused).unwrap().state();
        assert!(
            matches!(st, JobState::Queued | JobState::Downloading),
            "{st:?}"
        );
        for id in [&blockers[2], &paused] {
            m.cancel(id).unwrap();
        }
    }

    #[tokio::test]
    async fn paused_running_job_frees_its_slot_and_resume_waits_for_one() {
        let m = mgr();
        let blockers: Vec<String> = (0..MAX_PARALLEL_JOBS)
            .map(|i| {
                m.submit("block", "b", None, serde_json::json!({ "r": i }))
                    .unwrap()
            })
            .collect();
        for b in &blockers {
            wait_state(&m, b, JobState::Downloading).await;
        }
        // pausing a running job frees its slot for other work
        m.pause(&blockers[0]).unwrap();
        let next = m
            .submit("noop", "n", None, serde_json::json!({ "r": "n" }))
            .unwrap();
        assert_eq!(wait_done(&m, &next).await, JobState::Done);
        // all slots busy again: resume must wait (queued) instead of exceeding the limit
        let filler = m
            .submit("block", "f", None, serde_json::json!({ "r": "f" }))
            .unwrap();
        wait_state(&m, &filler, JobState::Downloading).await;
        m.resume(&blockers[0]).unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(m.get(&blockers[0]).unwrap().state(), JobState::Queued);
        assert!(
            *m.get(&blockers[0]).unwrap().pause_tx.borrow(),
            "runner stays paused without a slot"
        );
        m.cancel(&filler).unwrap();
        wait_state(&m, &blockers[0], JobState::Downloading).await;
        assert!(!*m.get(&blockers[0]).unwrap().pause_tx.borrow());
        assert_eq!(m.slots.available_permits(), 0);
        for b in &blockers {
            m.cancel(b).unwrap();
        }
        for b in &blockers {
            wait_done(&m, b).await;
        }
        assert_eq!(
            m.slots.available_permits(),
            MAX_PARALLEL_JOBS,
            "all slots returned"
        );
    }

    #[tokio::test]
    async fn idle_paused_jobs_do_not_trigger_periodic_emits() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        db.conn()
            .execute(
                "INSERT INTO jobs(id,kind,title,params,state,created_at,updated_at) VALUES('j1','noop','t','{}','downloading',1,1)",
                [],
            )
            .unwrap();
        let m = JobManager::new(Arc::new(engine()), db);
        m.restore().unwrap();
        assert_eq!(m.get("j1").unwrap().state(), JobState::Paused);
        assert!(
            !m.update_speeds(),
            "a paused job alone must not keep the emitter busy"
        );
    }

    async fn wait_done(m: &Arc<JobManager>, id: &str) -> JobState {
        for _ in 0..200 {
            let st = m.get(id).unwrap().state();
            if !st.is_active() {
                return st;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("job did not finish")
    }

    #[tokio::test]
    async fn job_lifecycle_and_dedupe() {
        let m = mgr();
        let (url, _) = serve(vec![1, 2, 3], Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let params =
            serde_json::json!({"url": url, "dest": dir.path().join("x").to_string_lossy()});
        let a = m.submit("dl", "t", None, params.clone()).unwrap();
        let b = m.submit("dl", "t", None, params).unwrap();
        assert_eq!(a, b, "identical active jobs are merged");
        assert_eq!(wait_done(&m, &a).await, JobState::Done);
        assert_eq!(std::fs::read(dir.path().join("x")).unwrap(), vec![1, 2, 3]);
    }

    #[tokio::test]
    async fn failure_is_recorded_and_retry_works() {
        let m = mgr();
        let id = m.submit("fail", "t", None, serde_json::json!({})).unwrap();
        assert_eq!(wait_done(&m, &id).await, JobState::Failed);
        assert_eq!(
            m.get(&id).unwrap().snapshot().error.unwrap().message,
            "boom"
        );
        let id2 = m.retry(&id).unwrap();
        assert_ne!(id, id2);
        assert!(m.get(&id).is_none());
    }

    #[tokio::test]
    async fn restore_marks_interrupted_jobs_paused() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        db.conn()
            .execute(
                "INSERT INTO jobs(id,kind,title,params,state,created_at,updated_at) VALUES('j1','noop','t','{}','downloading',1,1)",
                [],
            )
            .unwrap();
        let m = JobManager::new(Arc::new(engine()), db.clone());
        m.set_factory(Arc::new(
            |_: &str, _: &serde_json::Value| -> AppResult<Runner> {
                Ok(Box::new(
                    |_ctx: Arc<JobCtx>| -> BoxFuture<'static, AppResult<()>> {
                        Box::pin(async { Ok(()) })
                    },
                ))
            },
        ));
        m.restore().unwrap();
        assert_eq!(m.get("j1").unwrap().state(), JobState::Paused);
        m.resume("j1").unwrap();
        assert_eq!(wait_done(&m, "j1").await, JobState::Done);
        let st: String = db
            .conn()
            .query_row("SELECT state FROM jobs WHERE id='j1'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(st, "done");
    }
}
