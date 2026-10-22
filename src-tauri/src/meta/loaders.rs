//! Loader version metadata from the loaders' own official endpoints:
//! * Fabric:   https://meta.fabricmc.net/v2/...
//! * Forge:    https://maven.minecraftforge.net/net/minecraftforge/forge/maven-metadata.xml
//!             + promotions_slim.json (recommended / latest markers)
//! * NeoForge: https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge
//!             (1.20.1 builds live under net/neoforged/forge)
//!
//! Compatibility between a Minecraft version and a loader version is decided from
//! these lists, never assumed.

use crate::error::{AppError, AppResult};
use crate::net;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

pub const FABRIC_META: &str = "https://meta.fabricmc.net/v2";
pub const FORGE_MAVEN: &str = "https://maven.minecraftforge.net";
pub const NEOFORGE_MAVEN: &str = "https://maven.neoforged.net/releases";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LoaderVersion {
    pub version: String,
    /// Stable/recommended according to the loader's own metadata.
    pub stable: bool,
    pub recommended: bool,
    /// Beta/alpha builds — shown with a warning, never auto-selected.
    pub experimental: bool,
}

const TTL: Duration = Duration::from_secs(30 * 60);

// ---------------------------------------------------------------- Fabric

#[derive(Deserialize)]
struct FabricEntry {
    loader: FabricLoader,
}

#[derive(Deserialize)]
struct FabricLoader {
    version: String,
    stable: bool,
}

#[derive(Deserialize)]
struct FabricGame {
    version: String,
}

pub async fn fabric_versions(
    client: &reqwest::Client,
    cache: &Path,
    mc: &str,
) -> AppResult<Vec<LoaderVersion>> {
    let games: Vec<FabricGame> = net::cached_json(
        client,
        cache,
        "fabric-games",
        &format!("{FABRIC_META}/versions/game"),
        TTL,
    )
    .await?;
    if !games.iter().any(|g| g.version == mc) {
        return Ok(vec![]);
    }
    let list: Vec<FabricEntry> = net::cached_json(
        client,
        cache,
        &format!("fabric-loader-{}", cache_key(mc)),
        &format!("{FABRIC_META}/versions/loader/{}", urlencode(mc)),
        TTL,
    )
    .await?;
    // Fabric marks loader builds stable globally; newest first already.
    let first_stable = list.iter().position(|e| e.loader.stable);
    Ok(list
        .into_iter()
        .enumerate()
        .map(|(i, e)| LoaderVersion {
            recommended: Some(i) == first_stable,
            experimental: !e.loader.stable,
            stable: e.loader.stable,
            version: e.loader.version,
        })
        .collect())
}

pub fn fabric_profile_url(mc: &str, loader: &str) -> String {
    format!(
        "{FABRIC_META}/versions/loader/{}/{}/profile/json",
        urlencode(mc),
        urlencode(loader)
    )
}

// ---------------------------------------------------------------- Forge

#[derive(Deserialize)]
struct Promotions {
    promos: HashMap<String, String>,
}

pub async fn forge_versions(
    client: &reqwest::Client,
    cache: &Path,
    mc: &str,
) -> AppResult<Vec<LoaderVersion>> {
    let xml = cached_text(
        client,
        cache,
        "forge-maven-metadata",
        &format!("{FORGE_MAVEN}/net/minecraftforge/forge/maven-metadata.xml"),
    )
    .await?;
    let promos: Promotions = net::cached_json(
        client,
        cache,
        "forge-promotions",
        "https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json",
        TTL,
    )
    .await
    .unwrap_or(Promotions {
        promos: HashMap::new(),
    });
    let rec = promos.promos.get(&format!("{mc}-recommended")).cloned();
    let latest = promos.promos.get(&format!("{mc}-latest")).cloned();
    let prefix = format!("{mc}-");
    let mut out: Vec<LoaderVersion> = parse_maven_versions(&xml)
        .into_iter()
        .filter_map(|full| {
            let rest = full.strip_prefix(&prefix)?;
            // Some old builds carry a branch suffix: 1.7.10-10.13.4.1614-1.7.10
            let short = rest.split('-').next().unwrap_or(rest).to_string();
            Some(LoaderVersion {
                stable: rec.as_deref() == Some(short.as_str())
                    || latest.as_deref() == Some(short.as_str()),
                recommended: rec.as_deref() == Some(short.as_str()),
                experimental: false,
                version: rest.to_string(),
            })
        })
        .collect();
    out.sort_by(|a, b| crate::meta::mojang::cmp_dotted(&b.version, &a.version));
    Ok(out)
}

/// Full Forge maven version, e.g. `1.21.1-52.1.20`.
pub fn forge_full_version(mc: &str, loader: &str) -> String {
    format!("{mc}-{loader}")
}

pub fn forge_installer_url(mc: &str, loader: &str) -> String {
    let full = forge_full_version(mc, loader);
    format!("{FORGE_MAVEN}/net/minecraftforge/forge/{full}/forge-{full}-installer.jar")
}

// ---------------------------------------------------------------- NeoForge

/// Map a NeoForge version to its Minecraft version.
/// `21.1.264` → `1.21.1`, `20.4.0-beta` → `1.20.4`, `21.0.1` → `1.21`,
/// `26.1.2.122` → `26.1.2`, `26.3.0.95` → `26.3`. April-fools builds → None.
pub fn neoforge_mc_version(v: &str) -> Option<String> {
    let base = v.split(['-', '+']).next()?;
    let p: Vec<&str> = base.split('.').collect();
    let major: u32 = p.first()?.parse().ok()?;
    if major == 0 {
        return None;
    }
    if major >= 26 {
        if p.len() < 4 {
            return None;
        }
        let minor = p[1];
        let patch = p[2];
        return Some(if patch == "0" {
            format!("{major}.{minor}")
        } else {
            format!("{major}.{minor}.{patch}")
        });
    }
    let minor = p.get(1)?;
    Some(if *minor == "0" {
        format!("1.{major}")
    } else {
        format!("1.{major}.{minor}")
    })
}

/// Versions from the NeoForged Maven `maven-metadata.xml` (oldest first). The
/// standard Maven file is used because mirrors serve it as well.
async fn neoforge_maven_versions(
    client: &reqwest::Client,
    cache: &Path,
    artifact: &str,
) -> AppResult<Vec<String>> {
    let xml = cached_text(
        client,
        cache,
        &format!("neoforge-maven-{artifact}"),
        &format!("{NEOFORGE_MAVEN}/net/neoforged/{artifact}/maven-metadata.xml"),
    )
    .await?;
    Ok(parse_maven_versions(&xml))
}

pub async fn neoforge_versions(
    client: &reqwest::Client,
    cache: &Path,
    mc: &str,
) -> AppResult<Vec<LoaderVersion>> {
    if mc == "1.20.1" {
        let versions = neoforge_maven_versions(client, cache, "forge").await?;
        let mut out: Vec<LoaderVersion> = versions
            .into_iter()
            .filter(|v| v.starts_with("1.20.1-"))
            .map(|v| LoaderVersion {
                experimental: false,
                stable: true,
                recommended: false,
                version: v,
            })
            .collect();
        out.reverse();
        if let Some(f) = out.first_mut() {
            f.recommended = true;
        }
        return Ok(out);
    }
    let versions = neoforge_maven_versions(client, cache, "neoforge").await?;
    let mut out: Vec<LoaderVersion> = versions
        .into_iter()
        .filter(|v| neoforge_mc_version(v).as_deref() == Some(mc))
        .map(|v| {
            let exp = v.contains("beta") || v.contains("alpha") || v.contains("snapshot");
            LoaderVersion {
                experimental: exp,
                stable: !exp,
                recommended: false,
                version: v,
            }
        })
        .collect();
    out.reverse(); // API lists oldest first
    if let Some(f) = out.iter_mut().find(|v| v.stable) {
        f.recommended = true;
    }
    Ok(out)
}

pub fn neoforge_installer_url(mc: &str, v: &str) -> String {
    if mc == "1.20.1" {
        format!("{NEOFORGE_MAVEN}/net/neoforged/forge/{v}/forge-{v}-installer.jar")
    } else {
        format!("{NEOFORGE_MAVEN}/net/neoforged/neoforge/{v}/neoforge-{v}-installer.jar")
    }
}

// ---------------------------------------------------------------- helpers

pub async fn versions_for(
    client: &reqwest::Client,
    cache: &Path,
    loader: &str,
    mc: &str,
) -> AppResult<Vec<LoaderVersion>> {
    match loader {
        "fabric" => fabric_versions(client, cache, mc).await,
        "forge" => forge_versions(client, cache, mc).await,
        "neoforge" => neoforge_versions(client, cache, mc).await,
        "vanilla" => Ok(vec![]),
        other => Err(AppError::invalid(format!("不支持的加载器：{other}"))),
    }
}

/// Verify against official metadata that `loader_version` exists for `mc`.
pub async fn check_compat(
    client: &reqwest::Client,
    cache: &Path,
    loader: &str,
    mc: &str,
    loader_version: &str,
) -> AppResult<LoaderVersion> {
    let list = versions_for(client, cache, loader, mc).await?;
    list.into_iter()
        .find(|v| v.version == loader_version)
        .ok_or_else(|| {
            AppError::new(
                "incompatible",
                format!(
                    "{} {loader_version} 不支持 Minecraft {mc}（官方元数据中没有这个组合）",
                    loader_display(loader)
                ),
            )
        })
}

pub fn loader_display(l: &str) -> &'static str {
    match l {
        "fabric" => "Fabric",
        "forge" => "Forge",
        "neoforge" => "NeoForge",
        _ => "原版",
    }
}

fn parse_maven_versions(xml: &str) -> Vec<String> {
    let re = regex::Regex::new(r"<version>([^<]+)</version>").expect("regex");
    re.captures_iter(xml).map(|c| c[1].to_string()).collect()
}

async fn cached_text(
    client: &reqwest::Client,
    cache: &Path,
    key: &str,
    url: &str,
) -> AppResult<String> {
    let file = cache.join(format!("{key}.txt"));
    if let Ok(m) = std::fs::metadata(&file)
        && m.modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|a| a < TTL)
            .unwrap_or(false)
        && let Ok(s) = std::fs::read_to_string(&file)
    {
        return Ok(s);
    }
    match net::fetch_bytes(client, url).await {
        Ok(b) => {
            let s = String::from_utf8_lossy(&b).to_string();
            let _ = std::fs::create_dir_all(cache);
            let _ = std::fs::write(&file, &s);
            Ok(s)
        }
        Err(e) => std::fs::read_to_string(&file).map_err(|_| e),
    }
}

fn cache_key(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn urlencode(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn neoforge_version_mapping() {
        assert_eq!(neoforge_mc_version("21.1.264").as_deref(), Some("1.21.1"));
        assert_eq!(
            neoforge_mc_version("20.4.0-beta").as_deref(),
            Some("1.20.4")
        );
        assert_eq!(neoforge_mc_version("21.0.167").as_deref(), Some("1.21"));
        assert_eq!(neoforge_mc_version("21.11.48").as_deref(), Some("1.21.11"));
        assert_eq!(neoforge_mc_version("26.1.2.122").as_deref(), Some("26.1.2"));
        assert_eq!(neoforge_mc_version("26.3.0.95").as_deref(), Some("26.3"));
        assert_eq!(
            neoforge_mc_version("26.1.0.0-alpha.1+snapshot-1").as_deref(),
            Some("26.1")
        );
        assert_eq!(neoforge_mc_version("0.25w14craftmine.3-beta"), None);
    }

    #[test]
    fn maven_metadata_parsing() {
        let xml = "<metadata><versioning><versions><version>1.21.1-52.1.20</version><version>1.7.10-10.13.4.1614-1.7.10</version></versions></versioning></metadata>";
        assert_eq!(
            parse_maven_versions(xml),
            vec!["1.21.1-52.1.20", "1.7.10-10.13.4.1614-1.7.10"]
        );
    }

    #[test]
    fn installer_urls() {
        assert_eq!(
            forge_installer_url("1.21.1", "52.1.20"),
            "https://maven.minecraftforge.net/net/minecraftforge/forge/1.21.1-52.1.20/forge-1.21.1-52.1.20-installer.jar"
        );
        assert_eq!(
            neoforge_installer_url("1.21.1", "21.1.264"),
            "https://maven.neoforged.net/releases/net/neoforged/neoforge/21.1.264/neoforge-21.1.264-installer.jar"
        );
        assert!(
            neoforge_installer_url("1.20.1", "1.20.1-47.1.106")
                .contains("/net/neoforged/forge/1.20.1-47.1.106/")
        );
        assert_eq!(
            fabric_profile_url("1.21.1", "0.17.2"),
            "https://meta.fabricmc.net/v2/versions/loader/1.21.1/0.17.2/profile/json"
        );
    }
}
