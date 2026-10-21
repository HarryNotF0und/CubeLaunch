//! Content platforms (Modrinth, CurseForge) behind one `ContentSource` trait, plus
//! dependency resolution, installation and management of installed content.

pub mod curseforge;
pub mod install;
pub mod local;
pub mod modmeta;
pub mod modrinth;
pub mod resolver;

use crate::error::{AppError, AppResult};
use crate::state::AppState;
use serde::{Deserialize, Serialize};

/// `mod` | `shader` | `resourcepack` | `modpack`
pub fn folder_for(kind: &str) -> AppResult<&'static str> {
    match kind {
        "mod" => Ok("mods"),
        "shader" => Ok("shaderpacks"),
        "resourcepack" => Ok("resourcepacks"),
        _ => Err(AppError::invalid(format!("无法安装此类内容到实例：{kind}"))),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchQuery {
    pub query: String,
    pub kind: String,
    pub game_version: Option<String>,
    pub loader: Option<String>,
    pub categories: Vec<String>,
    /// `relevance` | `downloads` | `updated` | `newest` | `follows`
    pub sort: String,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub source: String,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub categories: Vec<String>,
    pub game_versions: Vec<String>,
    pub date_modified: String,
    pub client_side: String,
    pub server_side: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub total: u64,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub source: String,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    /// Markdown (Modrinth) or HTML (CurseForge, sanitised by the UI as text).
    pub body: String,
    pub body_format: String,
    pub author: String,
    pub icon_url: Option<String>,
    pub downloads: u64,
    pub follows: u64,
    pub categories: Vec<String>,
    pub loaders: Vec<String>,
    pub game_versions: Vec<String>,
    pub client_side: String,
    pub server_side: String,
    pub kind: String,
    pub license: Option<String>,
    pub updated: String,
    pub page_url: String,
    pub links: Vec<Link>,
    pub gallery: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContentFile {
    pub url: Option<String>,
    pub file_name: String,
    pub size: u64,
    pub primary: bool,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Dependency {
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    /// `required` | `optional` | `incompatible` | `embedded`
    pub kind: String,
    pub file_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContentVersion {
    pub source: String,
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub version_number: String,
    pub game_versions: Vec<String>,
    pub loaders: Vec<String>,
    /// `release` | `beta` | `alpha`
    pub version_type: String,
    pub date_published: String,
    pub downloads: u64,
    pub files: Vec<ContentFile>,
    pub dependencies: Vec<Dependency>,
    pub changelog: Option<String>,
}

impl ContentVersion {
    pub fn primary_file(&self) -> Option<&ContentFile> {
        self.files
            .iter()
            .find(|f| f.primary)
            .or_else(|| self.files.first())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VersionFilter {
    pub game_version: Option<String>,
    pub loaders: Vec<String>,
}

#[async_trait::async_trait]
pub trait ContentSource: Send + Sync {
    fn name(&self) -> &'static str;
    async fn search(&self, q: &SearchQuery) -> AppResult<SearchResult>;
    async fn project(&self, id: &str) -> AppResult<Project>;
    async fn versions(&self, project_id: &str, f: &VersionFilter)
    -> AppResult<Vec<ContentVersion>>;
    async fn version(&self, version_id: &str) -> AppResult<ContentVersion>;
    /// Batch project lookup (titles, sides) for dependency display.
    async fn projects(&self, ids: &[String]) -> AppResult<Vec<Project>>;
}

/// Loaders whose mods run on an instance with `loader` on Minecraft `mc`.
pub fn compatible_mod_loaders(loader: &str, mc: &str) -> Vec<String> {
    match loader {
        "fabric" => vec!["fabric".into()],
        "forge" => vec!["forge".into()],
        // NeoForge for 1.20.1 is a Forge fork and still loads Forge mods.
        "neoforge" if mc == "1.20.1" => vec!["neoforge".into(), "forge".into()],
        "neoforge" => vec!["neoforge".into()],
        _ => vec![],
    }
}

/// Version filter used by default when installing into an instance.
pub fn filter_for(
    kind: &str,
    inst: &crate::instance::Instance,
    shader_loaders: &[String],
) -> AppResult<VersionFilter> {
    let gv = Some(inst.mc_version.clone());
    Ok(match kind {
        "mod" => {
            let l = compatible_mod_loaders(&inst.loader, &inst.mc_version);
            if l.is_empty() {
                return Err(AppError::new(
                    "no_loader",
                    "原版实例无法安装模组，请先为实例安装 Fabric、Forge 或 NeoForge",
                ));
            }
            VersionFilter {
                game_version: gv,
                loaders: l,
            }
        }
        "shader" => VersionFilter {
            game_version: gv,
            loaders: shader_loaders.to_vec(),
        },
        "resourcepack" => VersionFilter {
            game_version: gv,
            loaders: vec![],
        },
        "modpack" => VersionFilter {
            game_version: None,
            loaders: vec![],
        },
        other => return Err(AppError::invalid(format!("未知内容类型 {other}"))),
    })
}

pub fn source(state: &AppState, name: &str) -> AppResult<Box<dyn ContentSource>> {
    match name {
        "modrinth" => Ok(Box::new(modrinth::Modrinth::new(state.client()))),
        "curseforge" => Ok(Box::new(curseforge::CurseForge::new(
            state.client(),
            curseforge::api_key()?,
        )?)),
        other => Err(AppError::invalid(format!("未知内容来源 {other}"))),
    }
}

/// Pick the best version: newest release, else newest beta, else newest alpha.
pub fn best_version(mut versions: Vec<ContentVersion>) -> Option<ContentVersion> {
    versions.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    for t in ["release", "beta", "alpha"] {
        if let Some(v) = versions.iter().find(|v| v.version_type == t) {
            return Some(v.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_compat() {
        assert_eq!(compatible_mod_loaders("fabric", "1.21.1"), vec!["fabric"]);
        assert_eq!(
            compatible_mod_loaders("neoforge", "1.20.1"),
            vec!["neoforge", "forge"]
        );
        assert_eq!(
            compatible_mod_loaders("neoforge", "1.21.1"),
            vec!["neoforge"]
        );
        assert!(compatible_mod_loaders("vanilla", "1.21.1").is_empty());
    }

    fn v(id: &str, t: &str, date: &str) -> ContentVersion {
        ContentVersion {
            source: "modrinth".into(),
            id: id.into(),
            project_id: "p".into(),
            name: id.into(),
            version_number: id.into(),
            game_versions: vec![],
            loaders: vec![],
            version_type: t.into(),
            date_published: date.into(),
            downloads: 0,
            files: vec![],
            dependencies: vec![],
            changelog: None,
        }
    }

    #[test]
    fn best_version_prefers_release() {
        let b = best_version(vec![
            v("beta-new", "beta", "2026-02"),
            v("rel-old", "release", "2025-01"),
            v("rel-new", "release", "2026-01"),
        ])
        .unwrap();
        assert_eq!(b.id, "rel-new");
        assert_eq!(
            best_version(vec![v("a", "alpha", "1"), v("b", "beta", "0")])
                .unwrap()
                .id,
            "b"
        );
        assert!(best_version(vec![]).is_none());
    }
}
