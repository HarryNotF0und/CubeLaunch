//! File download engine.
//!
//! * bounded global concurrency (semaphore) and optional global speed limit
//! * resumable downloads: data goes to `<dest>.part`, `Range` requests continue it;
//!   if the server ignores `Range` (HTTP 200) the part file is truncated and restarted
//! * size + hash verification before an atomic rename into place; failed files never
//!   reach the destination path
//! * retries with exponential backoff, falling through mirror → official URLs
//! * per-destination locks so two jobs needing the same library download it once

use crate::error::{AppError, AppResult};
use crate::net;
use crate::settings::{DownloadSettings, ProxySettings};
use futures_util::StreamExt;
use sha1::Digest;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, Weak};
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;
use tokio::sync::{Semaphore, watch};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hash {
    Sha1(String),
    Sha256(String),
    Sha512(String),
}

impl Hash {
    pub fn sha1(s: impl Into<String>) -> Self {
        Hash::Sha1(s.into().to_lowercase())
    }
}

#[derive(Debug, Clone)]
pub struct FileSpec {
    pub urls: Vec<String>,
    pub dest: PathBuf,
    pub size: Option<u64>,
    pub hash: Option<Hash>,
    /// Re-hash an existing destination file instead of trusting size only.
    pub verify_existing: bool,
}

impl FileSpec {
    /// A file from `url`; with a mirror enabled the mirror URL is tried first.
    pub fn new(url: impl Into<String>, dest: impl Into<PathBuf>) -> Self {
        let url = url.into();
        Self {
            urls: net::candidate_urls(&url),
            dest: dest.into(),
            size: None,
            hash: None,
            verify_existing: false,
        }
    }
    pub fn sha1(mut self, h: Option<&str>) -> Self {
        self.hash = h.filter(|s| !s.is_empty()).map(Hash::sha1);
        self
    }
    pub fn size(mut self, s: Option<u64>) -> Self {
        self.size = s.filter(|&s| s > 0);
        self
    }
}

/// Progress counters shared with a job.
#[derive(Default)]
pub struct Progress {
    pub total_bytes: AtomicU64,
    pub done_bytes: AtomicU64,
    pub total_files: AtomicU64,
    pub done_files: AtomicU64,
}

/// Control signals for one job.
#[derive(Clone)]
pub struct Control {
    pub cancel: CancellationToken,
    pub paused: watch::Receiver<bool>,
}

impl Control {
    pub fn standalone() -> (Self, watch::Sender<bool>) {
        let (tx, rx) = watch::channel(false);
        (
            Self {
                cancel: CancellationToken::new(),
                paused: rx,
            },
            tx,
        )
    }

    pub fn check(&self) -> AppResult<()> {
        if self.cancel.is_cancelled() {
            Err(AppError::cancelled())
        } else {
            Ok(())
        }
    }

    /// Block while paused; return Err if cancelled.
    pub async fn wait_unpaused(&self) -> AppResult<()> {
        let mut rx = self.paused.clone();
        loop {
            self.check()?;
            if !*rx.borrow_and_update() {
                return Ok(());
            }
            tokio::select! {
                _ = self.cancel.cancelled() => return Err(AppError::cancelled()),
                r = rx.changed() => { if r.is_err() { return Ok(()); } }
            }
        }
    }
}

struct RateLimiter {
    state: Mutex<(f64, Instant)>,
}

impl RateLimiter {
    async fn acquire(&self, bytes: usize, limit_kbps: u32) {
        if limit_kbps == 0 {
            return;
        }
        let rate = limit_kbps as f64 * 1024.0;
        let mut remaining = bytes as f64;
        while remaining > 0.0 {
            let wait = {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let now = Instant::now();
                let elapsed = now.duration_since(st.1).as_secs_f64();
                st.0 = (st.0 + elapsed * rate).min(rate);
                st.1 = now;
                let taken = remaining.min(st.0);
                st.0 -= taken;
                remaining -= taken;
                // Never reserve future tokens: dropping a cancelled/paused acquire
                // must not leave a large debt that stalls every other download.
                Duration::from_secs_f64(remaining.min(rate) / rate)
            };
            tokio::time::sleep(wait).await;
        }
    }
}

pub struct Engine {
    client: RwLock<reqwest::Client>,
    proxy: RwLock<ProxySettings>,
    settings: RwLock<DownloadSettings>,
    sem: RwLock<Arc<Semaphore>>,
    limiter: RateLimiter,
    locks: Mutex<HashMap<PathBuf, Weak<tokio::sync::Mutex<()>>>>,
}

#[derive(Debug)]
enum Attempt {
    Paused,
    Fatal(AppError),
    Retry(AppError),
}

impl Engine {
    pub fn new(dl: DownloadSettings, proxy: &ProxySettings) -> AppResult<Self> {
        Ok(Self {
            client: RwLock::new(net::build_client(proxy)?),
            proxy: RwLock::new(proxy.clone()),
            sem: RwLock::new(Arc::new(Semaphore::new(dl.concurrency.max(1) as usize))),
            settings: RwLock::new(dl),
            limiter: RateLimiter {
                state: Mutex::new((0.0, Instant::now())),
            },
            locks: Mutex::new(HashMap::new()),
        })
    }

    pub fn client(&self) -> reqwest::Client {
        self.client
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn settings(&self) -> DownloadSettings {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Apply new settings. Running downloads keep their permits; new ones use the new limit.
    pub fn reconfigure(&self, dl: DownloadSettings, proxy: &ProxySettings) -> AppResult<()> {
        let mut current_proxy = self.proxy.write().unwrap_or_else(|e| e.into_inner());
        if *current_proxy != *proxy {
            let client = net::build_client(proxy)?;
            *self.client.write().unwrap_or_else(|e| e.into_inner()) = client;
            *current_proxy = proxy.clone();
        }
        let conc = dl.concurrency.max(1) as usize;
        let changed = self.settings().concurrency as usize != conc;
        *self.settings.write().unwrap_or_else(|e| e.into_inner()) = dl;
        if changed {
            *self.sem.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(Semaphore::new(conc));
        }
        Ok(())
    }

    fn lock_for(&self, dest: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let mut map = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, w| w.strong_count() > 0);
        if let Some(l) = map.get(dest).and_then(|w| w.upgrade()) {
            return l;
        }
        let l = Arc::new(tokio::sync::Mutex::new(()));
        map.insert(dest.to_path_buf(), Arc::downgrade(&l));
        l
    }

    /// Download many files with bounded concurrency. Every file is attempted; the
    /// error lists how many failed so a retry only re-fetches what is missing.
    pub async fn download_all(
        &self,
        files: Vec<FileSpec>,
        progress: &Arc<Progress>,
        ctl: &Control,
    ) -> AppResult<()> {
        // de-duplicate identical destinations inside one batch
        let mut seen = std::collections::HashSet::new();
        let files: Vec<FileSpec> = files
            .into_iter()
            .filter(|f| seen.insert(f.dest.clone()))
            .collect();
        progress
            .total_files
            .fetch_add(files.len() as u64, Ordering::Relaxed);
        let known: u64 = files.iter().filter_map(|f| f.size).sum();
        progress.total_bytes.fetch_add(known, Ordering::Relaxed);

        let conc = (self.settings().concurrency.max(1) as usize) * 2;
        let results: Vec<(PathBuf, AppResult<()>)> =
            futures_util::stream::iter(files.into_iter().map(|f| {
                let progress = progress.clone();
                let ctl = ctl.clone();
                async move {
                    let dest = f.dest.clone();
                    let r = self.download_one(&f, &progress, &ctl).await;
                    if r.is_ok() {
                        progress.done_files.fetch_add(1, Ordering::Relaxed);
                    }
                    (dest, r)
                }
            }))
            .buffer_unordered(conc)
            .collect()
            .await;

        ctl.check()?;
        let failed: Vec<_> = results
            .into_iter()
            .filter_map(|(p, r)| r.err().map(|e| (p, e)))
            .collect();
        if failed.is_empty() {
            return Ok(());
        }
        if failed.iter().all(|(_, e)| e.is_cancelled()) {
            return Err(AppError::cancelled());
        }
        let (path, first) = &failed[0];
        let mut err = AppError::new(
            &first.code,
            format!("{} 个文件下载失败：{}", failed.len(), first.message),
        );
        err.detail = Some(crate::redact::redact(&format!(
            "{}: {}",
            path.display(),
            first.detail.clone().unwrap_or_default()
        )));
        Err(err)
    }

    /// Download one file to its destination (no-op when an identical file exists).
    pub async fn download_one(
        &self,
        f: &FileSpec,
        progress: &Arc<Progress>,
        ctl: &Control,
    ) -> AppResult<()> {
        let lock = self.lock_for(&f.dest);
        let _guard = tokio::select! {
            guard = lock.lock() => guard,
            _ = ctl.cancel.cancelled() => return Err(AppError::cancelled()),
        };
        let result = self.download_locked(f, progress, ctl).await;
        if result.as_ref().is_err_and(|e| e.is_cancelled()) {
            let _ = tokio::fs::remove_file(part_path(&f.dest)).await;
        }
        result
    }

    async fn download_locked(
        &self,
        f: &FileSpec,
        progress: &Arc<Progress>,
        ctl: &Control,
    ) -> AppResult<()> {
        ctl.wait_unpaused().await?;

        if existing_ok(f).await? {
            if f.size.is_none() {
                if let Ok(m) = tokio::fs::metadata(&f.dest).await {
                    progress.total_bytes.fetch_add(m.len(), Ordering::Relaxed);
                    progress.done_bytes.fetch_add(m.len(), Ordering::Relaxed);
                }
            } else {
                progress
                    .done_bytes
                    .fetch_add(f.size.unwrap_or(0), Ordering::Relaxed);
            }
            return Ok(());
        }
        if f.urls.is_empty() {
            return Err(AppError::new("no_source", "该文件没有可用的下载地址")
                .with_detail(f.dest.display()));
        }
        if let Some(parent) = f.dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }

        let retries = self.settings().retries;
        let mut last_err = AppError::new("network", "下载失败");
        // When size is unknown we add bytes to the total as they arrive.
        let mut counted: u64 = 0;
        for url in &f.urls {
            let mirror = net::is_mirror_url(url);
            // a mirror that failed for another file is skipped; the official URL follows
            if mirror && !net::candidate_urls_contains_mirror(url) {
                continue;
            }
            // mirrors get one retry before falling back to the official source
            let max_retries = if mirror { retries.min(1) } else { retries };
            let mut attempt = 0u32;
            loop {
                ctl.wait_unpaused().await?;
                let sem = self.sem.read().unwrap_or_else(|e| e.into_inner()).clone();
                let permit = tokio::select! {
                    p = sem.acquire_owned() => p.map_err(|_| AppError::new("internal", "下载队列已关闭"))?,
                    _ = ctl.cancel.cancelled() => return Err(AppError::cancelled()),
                };
                let r = self.try_download(url, f, progress, ctl, &mut counted).await;
                drop(permit);
                match r {
                    Ok(()) => return Ok(()),
                    Err(Attempt::Paused) => continue,
                    Err(Attempt::Fatal(e)) => {
                        if e.is_cancelled() {
                            let _ = tokio::fs::remove_file(part_path(&f.dest)).await;
                            return Err(e);
                        }
                        last_err = e;
                        break; // next URL
                    }
                    Err(Attempt::Retry(e)) => {
                        last_err = e;
                        attempt += 1;
                        if attempt > max_retries {
                            if mirror {
                                net::mark_mirror_failed(url);
                            }
                            break;
                        }
                        let backoff = Duration::from_millis(500u64 * 2u64.pow(attempt.min(5)))
                            + Duration::from_millis((rand_u32() % 400) as u64);
                        tokio::select! {
                            _ = tokio::time::sleep(backoff) => {},
                            _ = ctl.cancel.cancelled() => return Err(AppError::cancelled()),
                        }
                    }
                }
            }
        }
        Err(last_err)
    }

    async fn try_download(
        &self,
        url: &str,
        f: &FileSpec,
        progress: &Arc<Progress>,
        ctl: &Control,
        counted: &mut u64,
    ) -> Result<(), Attempt> {
        let part = part_path(&f.dest);
        let mut start = tokio::fs::metadata(&part)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if let Some(size) = f.size
            && start > size
        {
            let _ = tokio::fs::remove_file(&part).await;
            start = 0;
        }
        // progress already reflects `counted` bytes from earlier attempts; resync to `start`
        sync_counted(progress, counted, start, f.size.is_none());

        let client = self.client();
        let mut req = client.get(url);
        if start > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={start}-"));
        }
        let resp = tokio::select! {
            r = req.send() => r.map_err(|e| Attempt::Retry(AppError::from(e)))?,
            _ = ctl.cancel.cancelled() => return Err(Attempt::Fatal(AppError::cancelled())),
        };
        let status = resp.status();
        let mut append = false;
        match status.as_u16() {
            206 if start > 0 => append = true,
            200 => {}
            416 if start > 0 => {
                // Already have everything (or the part file is bogus): verify below.
                if f.size == Some(start) {
                    return self.finish(f, &part).await.map_err(|e| {
                        sync_counted(progress, counted, 0, f.size.is_none());
                        Attempt::Retry(e)
                    });
                }
                let _ = tokio::fs::remove_file(&part).await;
                sync_counted(progress, counted, 0, f.size.is_none());
                return Err(Attempt::Retry(AppError::new(
                    "network",
                    "续传位置无效，将重新下载",
                )));
            }
            404 | 410 | 403 => {
                return Err(Attempt::Fatal(
                    AppError::new("not_found", format!("服务器返回 HTTP {}", status.as_u16()))
                        .with_detail(url),
                ));
            }
            429 | 500..=599 => {
                return Err(Attempt::Retry(
                    AppError::new(
                        "network",
                        format!("服务器暂时不可用 (HTTP {})", status.as_u16()),
                    )
                    .with_detail(url),
                ));
            }
            _ => {
                return Err(Attempt::Fatal(
                    AppError::new("network", format!("服务器返回 HTTP {}", status.as_u16()))
                        .with_detail(url),
                ));
            }
        }
        if !append {
            // Server does not support resume (or fresh download): restart safely.
            sync_counted(progress, counted, 0, f.size.is_none());
        }
        let mut file = if append {
            tokio::fs::OpenOptions::new().append(true).open(&part).await
        } else {
            tokio::fs::File::create(&part).await
        }
        .map_err(|e| Attempt::Fatal(e.into()))?;

        let mut stream = resp.bytes_stream();
        let limit = self.settings().speed_limit_kbps;
        let mut paused_rx = ctl.paused.clone();
        let mut control_open = true;
        loop {
            let next = tokio::select! {
                n = stream.next() => n,
                _ = ctl.cancel.cancelled() => {
                    drop(file);
                    return Err(Attempt::Fatal(AppError::cancelled()));
                }
                changed = paused_rx.changed(), if control_open => {
                    if changed.is_err() {
                        control_open = false;
                        continue;
                    }
                    if *paused_rx.borrow() {
                        let _ = file.flush().await;
                        return Err(Attempt::Paused);
                    }
                    continue;
                }
            };
            match next {
                None => break,
                Some(Ok(chunk)) => {
                    let throttle = self.limiter.acquire(chunk.len(), limit);
                    tokio::pin!(throttle);
                    loop {
                        tokio::select! {
                            _ = &mut throttle => break,
                            _ = ctl.cancel.cancelled() => {
                                drop(file);
                                return Err(Attempt::Fatal(AppError::cancelled()));
                            },
                            changed = paused_rx.changed(), if control_open => {
                                if changed.is_err() {
                                    control_open = false;
                                } else if *paused_rx.borrow() {
                                    let _ = file.flush().await;
                                    return Err(Attempt::Paused);
                                }
                            }
                        }
                    }
                    file.write_all(&chunk)
                        .await
                        .map_err(|e| Attempt::Fatal(e.into()))?;
                    *counted += chunk.len() as u64;
                    progress
                        .done_bytes
                        .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    if f.size.is_none() {
                        progress
                            .total_bytes
                            .fetch_add(chunk.len() as u64, Ordering::Relaxed);
                    }
                    // `counted` includes resumed bytes, so it is the size of the part file.
                    if f.size.is_some_and(|size| *counted > size) {
                        drop(file);
                        let _ = tokio::fs::remove_file(&part).await;
                        sync_counted(progress, counted, 0, false);
                        return Err(Attempt::Retry(AppError::new(
                            "size_mismatch",
                            "下载内容超过预期大小",
                        )));
                    }
                }
                Some(Err(e)) => {
                    let _ = file.flush().await;
                    return Err(Attempt::Retry(AppError::from(e)));
                }
            }
        }
        file.flush().await.map_err(|e| Attempt::Fatal(e.into()))?;
        file.sync_all()
            .await
            .map_err(|e| Attempt::Fatal(e.into()))?;
        drop(file);
        self.finish(f, &part).await.map_err(|e| {
            sync_counted(progress, counted, 0, f.size.is_none());
            if e.code == "hash_mismatch" || e.code == "size_mismatch" {
                Attempt::Retry(e)
            } else {
                Attempt::Fatal(e)
            }
        })
    }

    /// Verify the part file and atomically move it into place.
    async fn finish(&self, f: &FileSpec, part: &Path) -> AppResult<()> {
        let len = tokio::fs::metadata(part).await?.len();
        if let Some(size) = f.size
            && len != size
        {
            let _ = tokio::fs::remove_file(part).await;
            return Err(AppError::new("size_mismatch", "文件大小与预期不符")
                .with_detail(format!("{}: expected {size}, got {len}", f.dest.display())));
        }
        if let Some(h) = &f.hash {
            let p = part.to_path_buf();
            let h2 = h.clone();
            let ok = tokio::task::spawn_blocking(move || verify_hash(&p, &h2))
                .await
                .map_err(|e| AppError::new("internal", "校验任务失败").with_detail(e))??;
            if !ok {
                let _ = tokio::fs::remove_file(part).await;
                return Err(
                    AppError::new("hash_mismatch", "文件校验失败（哈希不匹配），已丢弃")
                        .with_detail(f.dest.display()),
                );
            }
        }
        tokio::fs::rename(part, &f.dest).await?;
        Ok(())
    }
}

/// Adjust the progress counters so that this file contributes exactly `to` bytes.
fn sync_counted(progress: &Progress, counted: &mut u64, to: u64, unknown_size: bool) {
    if *counted > to {
        let d = *counted - to;
        progress.done_bytes.fetch_sub(d, Ordering::Relaxed);
        if unknown_size {
            progress.total_bytes.fetch_sub(d, Ordering::Relaxed);
        }
    } else if to > *counted {
        let d = to - *counted;
        progress.done_bytes.fetch_add(d, Ordering::Relaxed);
        if unknown_size {
            progress.total_bytes.fetch_add(d, Ordering::Relaxed);
        }
    }
    *counted = to;
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut s = dest.as_os_str().to_owned();
    s.push(".part");
    PathBuf::from(s)
}

async fn existing_ok(f: &FileSpec) -> AppResult<bool> {
    let meta = match tokio::fs::metadata(&f.dest).await {
        Ok(m) if m.is_file() => m,
        _ => return Ok(false),
    };
    if let Some(size) = f.size {
        if meta.len() != size {
            return Ok(false);
        }
        if !f.verify_existing {
            return Ok(true);
        }
    }
    match &f.hash {
        Some(h) => {
            let p = f.dest.clone();
            let h = h.clone();
            Ok(
                tokio::task::spawn_blocking(move || verify_hash(&p, &h).unwrap_or(false))
                    .await
                    .unwrap_or(false),
            )
        }
        // no size and no hash: trust the existing file
        None => Ok(f.size.is_some() || meta.len() > 0),
    }
}

pub fn verify_hash(path: &Path, h: &Hash) -> AppResult<bool> {
    let got = match h {
        Hash::Sha1(_) => file_digest::<sha1::Sha1>(path)?,
        Hash::Sha256(_) => file_digest::<sha2::Sha256>(path)?,
        Hash::Sha512(_) => file_digest::<sha2::Sha512>(path)?,
    };
    let want = match h {
        Hash::Sha1(s) | Hash::Sha256(s) | Hash::Sha512(s) => s,
    };
    Ok(got.eq_ignore_ascii_case(want))
}

pub fn file_digest<D: Digest + Default>(path: &Path) -> AppResult<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = D::default();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

pub fn sha1_file(path: &Path) -> AppResult<String> {
    file_digest::<sha1::Sha1>(path)
}

pub fn sha512_file(path: &Path) -> AppResult<String> {
    file_digest::<sha2::Sha512>(path)
}

fn rand_u32() -> u32 {
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    n ^ (n >> 7)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    #[derive(Clone, Copy, PartialEq)]
    pub enum Mode {
        Normal,
        NoRange,
        FailFirst,
        Corrupt,
        NotFound,
        Slow,
    }

    /// Minimal HTTP/1.1 server for tests. Supports `Range: bytes=N-`.
    pub async fn serve(body: Vec<u8>, mode: Mode) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits2 = hits.clone();
        let body = Arc::new(body);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let body = body.clone();
                let n = hits2.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let len = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..len]).to_string();
                    if mode == Mode::NotFound {
                        let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    if mode == Mode::FailFirst && n == 0 {
                        let _ = sock.write_all(b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let mut data: Vec<u8> = (*body).clone();
                    if mode == Mode::Corrupt {
                        data[0] ^= 0xff;
                    }
                    let range = req
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .and_then(|l| l.split('=').nth(1))
                        .and_then(|r| r.trim().trim_end_matches('-').parse::<usize>().ok());
                    let (status, slice) = match range {
                        Some(s) if mode != Mode::NoRange && s < data.len() => {
                            ("206 Partial Content", data[s..].to_vec())
                        }
                        _ => ("200 OK", data),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    if mode == Mode::Slow {
                        for c in slice.chunks(1024) {
                            if sock.write_all(c).await.is_err() {
                                return;
                            }
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                    } else {
                        let _ = sock.write_all(&slice).await;
                    }
                });
            }
        });
        (format!("http://{addr}/file"), hits)
    }

    pub fn engine() -> Engine {
        let dl = DownloadSettings {
            retries: 2,
            ..Default::default()
        };
        Engine::new(
            dl,
            &ProxySettings {
                mode: "none".into(),
                url: String::new(),
            },
        )
        .unwrap()
    }

    fn body() -> Vec<u8> {
        (0..200_000u32).map(|i| (i % 251) as u8).collect()
    }

    fn sha1_of(b: &[u8]) -> String {
        hex::encode(sha1::Sha1::digest(b))
    }

    #[tokio::test]
    async fn downloads_and_verifies() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a").join("f.bin");
        let f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        let p = Arc::new(Progress::default());
        let (ctl, _tx) = Control::standalone();
        engine().download_all(vec![f], &p, &ctl).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);
        assert_eq!(p.done_bytes.load(Ordering::Relaxed), b.len() as u64);
        assert_eq!(p.done_files.load(Ordering::Relaxed), 1);
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn hash_mismatch_never_reaches_destination() {
        let b = body();
        let (url, hits) = serve(b.clone(), Mode::Corrupt).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        let f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        let (ctl, _tx) = Control::standalone();
        let err = engine()
            .download_all(vec![f], &Arc::new(Progress::default()), &ctl)
            .await
            .unwrap_err();
        assert_eq!(err.code, "hash_mismatch");
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists());
        assert!(hits.load(Ordering::SeqCst) >= 2, "should retry");
    }

    #[tokio::test]
    async fn resumes_partial_file_with_range() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        std::fs::write(part_path(&dest), &b[..50_000]).unwrap();
        let f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        let p = Arc::new(Progress::default());
        let (ctl, _tx) = Control::standalone();
        engine().download_all(vec![f], &p, &ctl).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);
        assert_eq!(p.done_bytes.load(Ordering::Relaxed), b.len() as u64);
    }

    #[tokio::test]
    async fn restarts_when_server_ignores_range() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::NoRange).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        // garbage part file must be discarded, not appended to
        std::fs::write(part_path(&dest), vec![7u8; 30_000]).unwrap();
        let f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        let p = Arc::new(Progress::default());
        let (ctl, _tx) = Control::standalone();
        engine().download_all(vec![f], &p, &ctl).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);
        assert_eq!(p.done_bytes.load(Ordering::Relaxed), b.len() as u64);
    }

    #[tokio::test]
    async fn retries_transient_errors_and_falls_back_to_next_url() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::FailFirst).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        let f = FileSpec::new(&url, &dest).sha1(Some(&sha1_of(&b)));
        let (ctl, _tx) = Control::standalone();
        engine()
            .download_all(vec![f], &Arc::new(Progress::default()), &ctl)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);

        let (bad, _) = serve(vec![], Mode::NotFound).await;
        let (good, _) = serve(b.clone(), Mode::Normal).await;
        let dest2 = dir.path().join("g.bin");
        let mut f = FileSpec::new(&bad, &dest2).sha1(Some(&sha1_of(&b)));
        f.urls.push(good);
        engine()
            .download_all(vec![f], &Arc::new(Progress::default()), &ctl)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&dest2).unwrap(), b);
    }

    #[tokio::test]
    async fn cancel_stops_and_cleans_up() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::Slow).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        let f = FileSpec::new(&url, &dest).size(Some(b.len() as u64));
        let (ctl, _tx) = Control::standalone();
        let c2 = ctl.cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            c2.cancel();
        });
        let err = engine()
            .download_all(vec![f], &Arc::new(Progress::default()), &ctl)
            .await
            .unwrap_err();
        assert!(err.is_cancelled());
        assert!(!dest.exists());
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn pause_keeps_part_and_resume_finishes() {
        let b = body();
        let (url, _) = serve(b.clone(), Mode::Slow).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        let f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        let (ctl, tx) = Control::standalone();
        let p = Arc::new(Progress::default());
        let e = Arc::new(engine());
        let (e2, p2, c2, d2) = (e.clone(), p.clone(), ctl.clone(), dest.clone());
        let h = tokio::spawn(async move { e2.download_all(vec![f], &p2, &c2).await });
        tokio::time::sleep(Duration::from_millis(200)).await;
        tx.send(true).unwrap();
        tokio::time::sleep(Duration::from_millis(200)).await;
        let partial = std::fs::metadata(part_path(&d2))
            .map(|m| m.len())
            .unwrap_or(0);
        assert!(partial > 0 && partial < b.len() as u64, "partial={partial}");
        assert!(!dest.exists());
        tx.send(false).unwrap();
        h.await.unwrap().unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b);
        assert_eq!(p.done_bytes.load(Ordering::Relaxed), b.len() as u64);
    }

    #[tokio::test]
    async fn cancelling_low_rate_download_is_prompt_and_cleans_part() {
        let (url, _) = serve(vec![42; 65536], Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("slow.bin");
        let e = Arc::new(
            Engine::new(
                DownloadSettings {
                    speed_limit_kbps: 1,
                    ..Default::default()
                },
                &ProxySettings {
                    mode: "none".into(),
                    ..Default::default()
                },
            )
            .unwrap(),
        );
        let (ctl, _pause) = Control::standalone();
        let cancel = ctl.cancel.clone();
        let task_dest = dest.clone();
        let mut task = tokio::spawn(async move {
            e.download_one(
                &FileSpec::new(url, task_dest),
                &Arc::new(Progress::default()),
                &ctl,
            )
            .await
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            while !part_path(&dest).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel.cancel();
        let result = tokio::time::timeout(Duration::from_secs(1), &mut task).await;
        if result.is_err() {
            task.abort();
        }
        assert!(result.unwrap().unwrap().unwrap_err().is_cancelled());
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn pausing_low_rate_download_releases_request_and_resumes() {
        let body = vec![42; 65536];
        let (url, hits) = serve(body.clone(), Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("slow.bin");
        let proxy = ProxySettings {
            mode: "none".into(),
            ..Default::default()
        };
        let e = Arc::new(
            Engine::new(
                DownloadSettings {
                    speed_limit_kbps: 1,
                    ..Default::default()
                },
                &proxy,
            )
            .unwrap(),
        );
        let (ctl, pause) = Control::standalone();
        let task_engine = e.clone();
        let task_dest = dest.clone();
        let task = tokio::spawn(async move {
            task_engine
                .download_one(
                    &FileSpec::new(url, task_dest),
                    &Arc::new(Progress::default()),
                    &ctl,
                )
                .await
        });
        tokio::time::timeout(Duration::from_secs(3), async {
            while !part_path(&dest).exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        pause.send(true).unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!task.is_finished());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        e.reconfigure(DownloadSettings::default(), &proxy).unwrap();
        pause.send(false).unwrap();
        tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(std::fs::read(dest).unwrap(), body);
    }

    #[tokio::test]
    async fn cancelling_while_paused_removes_existing_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("paused.bin");
        std::fs::write(part_path(&dest), b"partial").unwrap();
        let (ctl, pause) = Control::standalone();
        pause.send_replace(true);
        let cancel = ctl.cancel.clone();
        let task_dest = dest.clone();
        let task = tokio::spawn(async move {
            engine()
                .download_one(
                    &FileSpec::new("http://127.0.0.1:1/unused", task_dest),
                    &Arc::new(Progress::default()),
                    &ctl,
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(30)).await;
        cancel.cancel();
        assert!(
            tokio::time::timeout(Duration::from_secs(1), task)
                .await
                .unwrap()
                .unwrap()
                .unwrap_err()
                .is_cancelled()
        );
        assert!(!part_path(&dest).exists());
    }

    #[tokio::test]
    async fn cancelled_rate_reservation_leaves_no_future_debt() {
        let limiter = RateLimiter {
            state: Mutex::new((0.0, Instant::now())),
        };
        assert!(
            tokio::time::timeout(Duration::from_millis(20), limiter.acquire(65536, 1))
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(1), limiter.acquire(1, 1))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn dropped_pause_sender_does_not_spin_or_block_download() {
        let (url, _) = serve(vec![1, 2, 3], Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let (ctl, tx) = Control::standalone();
        drop(tx);
        tokio::time::timeout(
            Duration::from_secs(2),
            engine().download_one(
                &FileSpec::new(url, dir.path().join("file")),
                &Arc::new(Progress::default()),
                &ctl,
            ),
        )
        .await
        .unwrap()
        .unwrap();
    }

    #[tokio::test]
    async fn existing_valid_file_is_reused() {
        let b = body();
        let (url, hits) = serve(b.clone(), Mode::Normal).await;
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("f.bin");
        std::fs::write(&dest, &b).unwrap();
        let mut f = FileSpec::new(&url, &dest)
            .sha1(Some(&sha1_of(&b)))
            .size(Some(b.len() as u64));
        f.verify_existing = true;
        let (ctl, _tx) = Control::standalone();
        engine()
            .download_all(vec![f.clone(), f], &Arc::new(Progress::default()), &ctl)
            .await
            .unwrap();
        assert_eq!(hits.load(Ordering::SeqCst), 0);
    }
}
