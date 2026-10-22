//! HTTP client construction (proxy, UA, timeouts), mirror URL mapping and a small
//! on-disk metadata cache that lets the UI show stale data while offline.

use crate::error::{AppError, AppResult};
use crate::settings::ProxySettings;
use serde::de::DeserializeOwned;
use std::path::PathBuf;
use std::sync::{Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime};

pub const USER_AGENT: &str = concat!(
    "CubeLaunch/",
    env!("CARGO_PKG_VERSION"),
    " (github.com/HarryNotF0und/CubeLaunch)"
);

pub fn build_client(proxy: &ProxySettings) -> AppResult<reqwest::Client> {
    let mut b = reqwest::Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(16)
        .redirect(reqwest::redirect::Policy::limited(8));
    match proxy.mode.as_str() {
        "none" => b = b.no_proxy(),
        "manual" if !proxy.url.trim().is_empty() => {
            let p = reqwest::Proxy::all(proxy.url.trim())
                .map_err(|e| AppError::invalid("代理地址无效").with_detail(e))?;
            b = b.proxy(p);
        }
        _ => {} // system proxy via env vars (reqwest default)
    }
    b.build()
        .map_err(|e| AppError::new("internal", "无法创建网络客户端").with_detail(e))
}

// ---------------------------------------------------------------------------
// Mirrors
// ---------------------------------------------------------------------------

/// `official` | `china`. `china` routes Mojang / loader metadata and files through
/// BMCLAPI and Modrinth through MCIM, always keeping the official URL as fallback.
static MIRROR_MODE: RwLock<String> = RwLock::new(String::new());
/// Mirror hosts that recently failed, skipped until the instant stored.
static MIRROR_DOWN: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
const MIRROR_COOLDOWN: Duration = Duration::from_secs(10 * 60);

pub const BMCLAPI: &str = "https://bmclapi2.bangbang93.com";
pub const MCIM: &str = "https://mod.mcimirror.top";

/// Normalise stored values (`bmclapi` was the old name of the files-only mirror).
pub fn normalize_mirror(mode: &str) -> &'static str {
    match mode {
        "china" | "bmclapi" => "china",
        _ => "official",
    }
}

pub fn set_mirror_mode(mode: &str) {
    *MIRROR_MODE.write().unwrap_or_else(|e| e.into_inner()) = normalize_mirror(mode).to_string();
    MIRROR_DOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

pub fn mirror_mode() -> String {
    let m = MIRROR_MODE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if m.is_empty() { "official".into() } else { m }
}

/// Mirror equivalent of an official URL in China mode.
pub fn china_mirror(url: &str) -> Option<String> {
    let bm = |p: &str| format!("{BMCLAPI}{p}");
    let map: [(&str, String); 13] = [
        ("https://piston-meta.mojang.com", bm("")),
        ("https://launchermeta.mojang.com", bm("")),
        ("https://piston-data.mojang.com", bm("")),
        ("https://launcher.mojang.com", bm("")),
        ("https://libraries.minecraft.net", bm("/maven")),
        ("https://resources.download.minecraft.net", bm("/assets")),
        ("https://meta.fabricmc.net", bm("/fabric-meta")),
        ("https://maven.fabricmc.net", bm("/maven")),
        ("https://maven.minecraftforge.net", bm("/maven")),
        ("https://maven.neoforged.net/releases", bm("/maven")),
        ("https://api.modrinth.com", format!("{MCIM}/modrinth")),
        ("https://cdn.modrinth.com", MCIM.to_string()),
        (
            "https://staging-api.modrinth.com",
            format!("{MCIM}/modrinth"),
        ),
    ];
    for (from, to) in map {
        if let Some(rest) = url.strip_prefix(from)
            && (rest.is_empty() || rest.starts_with('/') || rest.starts_with('?'))
        {
            return Some(format!("{to}{rest}"));
        }
    }
    None
}

fn host_of(u: &str) -> String {
    url::Url::parse(u)
        .ok()
        .and_then(|p| p.host_str().map(String::from))
        .unwrap_or_default()
}

fn mirror_is_down(u: &str) -> bool {
    let host = host_of(u);
    let mut down = MIRROR_DOWN.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    down.retain(|(_, until)| *until > now);
    down.iter().any(|(h, _)| *h == host)
}

/// Whether a mirror URL is currently usable (its host is not cooling down).
pub fn candidate_urls_contains_mirror(mirror_url: &str) -> bool {
    !mirror_is_down(mirror_url)
}

pub fn is_mirror_url(u: &str) -> bool {
    u.starts_with(BMCLAPI) || u.starts_with(MCIM)
}

/// Record a failure of a mirror URL so the host is skipped for a while.
/// Official URLs are never marked.
pub fn mark_mirror_failed(u: &str) {
    let host = host_of(u);
    if !is_mirror_url(u) || host.is_empty() {
        return;
    }
    let mut down = MIRROR_DOWN.lock().unwrap_or_else(|e| e.into_inner());
    if !down.iter().any(|(h, _)| *h == host) {
        tracing::warn!("mirror {host} failed, using official sources for 10 min");
        down.push((host, Instant::now() + MIRROR_COOLDOWN));
    }
}

/// Candidate URLs in order of preference: the mirror (when enabled and not in
/// cooldown) then the official URL. File hashes always come from metadata, so a
/// bad mirror cannot inject files that pass verification.
pub fn candidate_urls(url: &str) -> Vec<String> {
    let mut v = Vec::with_capacity(2);
    if mirror_mode() == "china"
        && let Some(m) = china_mirror(url)
        && !mirror_is_down(&m)
    {
        v.push(m);
    }
    v.push(url.to_string());
    v
}

/// Send a request, trying the mirror first and falling back to the official URL
/// on connection errors or non-success statuses from the mirror.
pub async fn send(
    client: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    headers: &[(&str, &str)],
    json: Option<&serde_json::Value>,
) -> AppResult<reqwest::Response> {
    let candidates = candidate_urls(url);
    let n = candidates.len();
    for (i, u) in candidates.into_iter().enumerate() {
        let last = i + 1 == n;
        let mut req = client.request(method.clone(), &u);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        if let Some(j) = json {
            req = req.json(j);
        }
        match req.send().await {
            Ok(r) if last || r.status().is_success() => return Ok(r),
            Ok(r) => {
                // a single missing file is not a broken mirror
                tracing::debug!("mirror {u} returned {}", r.status());
                if r.status().as_u16() != 404 {
                    mark_mirror_failed(&u);
                }
            }
            Err(e) if last => return Err(e.into()),
            Err(_) => mark_mirror_failed(&u),
        }
    }
    Err(AppError::new("network", "没有可用的下载地址").with_detail(url))
}

/// Fetch JSON with a disk cache. Fresh cache (< ttl) is returned without network.
/// On network failure a stale cache is returned so the UI keeps working offline.
pub async fn cached_json<T: DeserializeOwned>(
    client: &reqwest::Client,
    cache_dir: &std::path::Path,
    key: &str,
    url: &str,
    ttl: Duration,
) -> AppResult<T> {
    let file: PathBuf = cache_dir.join(format!("{key}.json"));
    if let Ok(meta) = std::fs::metadata(&file) {
        let fresh = meta
            .modified()
            .ok()
            .and_then(|m| SystemTime::now().duration_since(m).ok())
            .map(|age| age < ttl)
            .unwrap_or(false);
        if fresh
            && let Ok(bytes) = std::fs::read(&file)
            && let Ok(v) = serde_json::from_slice(&bytes)
        {
            return Ok(v);
        }
    }
    match fetch_bytes(client, url).await {
        Ok(bytes) => {
            let v: T = serde_json::from_slice(&bytes)?;
            let _ = std::fs::create_dir_all(cache_dir);
            let tmp = file.with_extension("json.tmp");
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::rename(&tmp, &file);
            }
            Ok(v)
        }
        Err(e) => {
            if let Ok(bytes) = std::fs::read(&file)
                && let Ok(v) = serde_json::from_slice(&bytes)
            {
                tracing::warn!("using stale cache for {key}: {e}");
                return Ok(v);
            }
            Err(e)
        }
    }
}

pub async fn fetch_bytes(client: &reqwest::Client, url: &str) -> AppResult<Vec<u8>> {
    let resp = send(client, reqwest::Method::GET, url, &[], None).await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(
            AppError::new("network", format!("服务器返回 HTTP {}", status.as_u16()))
                .with_detail(url),
        );
    }
    Ok(resp.bytes().await?.to_vec())
}

pub async fn fetch_json<T: DeserializeOwned>(client: &reqwest::Client, url: &str) -> AppResult<T> {
    let b = fetch_bytes(client, url).await?;
    serde_json::from_slice(&b).map_err(|e| {
        AppError::new("parse", "服务器返回的数据格式无法解析").with_detail(format!("{url}: {e}"))
    })
}

/// Accept only https URLs (plus http for localhost in tests) for third-party metadata.
pub fn is_safe_download_url(u: &str) -> bool {
    match url::Url::parse(u) {
        Ok(p) => {
            p.scheme() == "https"
                || (p.scheme() == "http"
                    && matches!(p.host_str(), Some("127.0.0.1") | Some("localhost")))
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn china_mirror_mapping_and_fallback() {
        set_mirror_mode("official");
        let u = "https://libraries.minecraft.net/a/b/c.jar";
        assert_eq!(candidate_urls(u), vec![u.to_string()]);
        set_mirror_mode("bmclapi"); // legacy value maps to china
        assert_eq!(mirror_mode(), "china");
        let c = candidate_urls(u);
        assert_eq!(c, vec![format!("{BMCLAPI}/maven/a/b/c.jar"), u.to_string()]);
        assert_eq!(
            china_mirror("https://piston-meta.mojang.com/mc/game/version_manifest_v2.json")
                .unwrap(),
            format!("{BMCLAPI}/mc/game/version_manifest_v2.json")
        );
        assert_eq!(
            china_mirror("https://meta.fabricmc.net/v2/versions/game").unwrap(),
            format!("{BMCLAPI}/fabric-meta/v2/versions/game")
        );
        assert_eq!(
            china_mirror("https://api.modrinth.com/v2/project/sodium").unwrap(),
            format!("{MCIM}/modrinth/v2/project/sodium")
        );
        assert_eq!(
            china_mirror("https://cdn.modrinth.com/data/x/y.jar").unwrap(),
            format!("{MCIM}/data/x/y.jar")
        );
        // never mirrored: auth, CurseForge, look-alike hosts
        assert!(china_mirror("https://login.microsoftonline.com/x").is_none());
        assert!(china_mirror("https://api.curseforge.com/v1/mods").is_none());
        assert!(china_mirror("https://api.modrinth.com.evil.com/x").is_none());
        // a failed mirror host is skipped (cooldown), official stays
        mark_mirror_failed(&format!("{MCIM}/modrinth/v2/x"));
        assert_eq!(
            candidate_urls("https://api.modrinth.com/v2/x"),
            vec!["https://api.modrinth.com/v2/x".to_string()]
        );
        assert_eq!(candidate_urls(u).len(), 2, "other mirror host unaffected");
        mark_mirror_failed(u); // official URLs are never marked
        assert_eq!(candidate_urls(u).len(), 2);
        set_mirror_mode("official");
    }

    #[test]
    fn url_safety() {
        assert!(is_safe_download_url("https://cdn.modrinth.com/a.jar"));
        assert!(!is_safe_download_url("http://evil.com/a.jar"));
        assert!(!is_safe_download_url("file:///etc/passwd"));
    }
}
