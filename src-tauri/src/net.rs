//! HTTP client construction (proxy, UA, timeouts), mirror URL mapping and a small
//! on-disk metadata cache that lets the UI show stale data while offline.

use crate::error::{AppError, AppResult};
use crate::settings::{DownloadSettings, ProxySettings};
use serde::de::DeserializeOwned;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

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

/// Candidate URLs for a file download, in order of preference. With a mirror
/// configured the mirror comes first and the official URL is the fallback; the
/// expected hash is always the official one, so a bad mirror cannot inject files.
pub fn candidate_urls(url: &str, dl: &DownloadSettings) -> Vec<String> {
    let mut v = Vec::with_capacity(2);
    if dl.mirror == "bmclapi"
        && let Some(m) = bmclapi(url)
    {
        v.push(m);
    }
    v.push(url.to_string());
    v
}

fn bmclapi(url: &str) -> Option<String> {
    const BASE: &str = "https://bmclapi2.bangbang93.com";
    let map: [(&str, String); 7] = [
        ("https://piston-data.mojang.com", BASE.to_string()),
        ("https://launcher.mojang.com", BASE.to_string()),
        ("https://libraries.minecraft.net", format!("{BASE}/maven")),
        (
            "https://resources.download.minecraft.net",
            format!("{BASE}/assets"),
        ),
        ("https://maven.minecraftforge.net", format!("{BASE}/maven")),
        ("https://maven.fabricmc.net", format!("{BASE}/maven")),
        (
            "https://maven.neoforged.net/releases",
            format!("{BASE}/maven"),
        ),
    ];
    for (from, to) in map {
        if let Some(rest) = url.strip_prefix(from) {
            return Some(format!("{to}{rest}"));
        }
    }
    None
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
    let resp = client.get(url).send().await?;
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
    fn mirror_keeps_official_fallback() {
        let mut dl = DownloadSettings::default();
        let u = "https://libraries.minecraft.net/a/b/c.jar";
        assert_eq!(candidate_urls(u, &dl), vec![u.to_string()]);
        dl.mirror = "bmclapi".into();
        let c = candidate_urls(u, &dl);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], "https://bmclapi2.bangbang93.com/maven/a/b/c.jar");
        assert_eq!(c[1], u);
        // unknown host: no mirror
        assert_eq!(candidate_urls("https://cdn.modrinth.com/x", &dl).len(), 1);
    }

    #[test]
    fn url_safety() {
        assert!(is_safe_download_url("https://cdn.modrinth.com/a.jar"));
        assert!(!is_safe_download_url("http://evil.com/a.jar"));
        assert!(!is_safe_download_url("file:///etc/passwd"));
    }
}
