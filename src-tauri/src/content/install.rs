//! Content installation job: download confirmed versions to a staging folder with
//! hash verification, then move each file into the instance folder. Replaced files
//! are archived for rollback.

use super::local::{self, Installed};
use super::*;
use crate::download::{FileSpec, Hash};
use crate::instance::{self, Instance};
use crate::jobs::JobCtx;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobItem {
    pub source: String,
    pub project_id: String,
    pub version_id: String,
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub dependency_of: Option<String>,
    #[serde(default)]
    pub client_side: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobParams {
    pub instance_id: String,
    pub items: Vec<JobItem>,
}

fn safe_file_name(n: &str) -> AppResult<&str> {
    if n.is_empty() || n.contains('/') || n.contains('\\') || n.contains("..") || n.contains(':') || n.starts_with('.') {
        return Err(AppError::new("invalid_meta", "内容文件名不安全，已拒绝").with_detail(n));
    }
    Ok(n)
}

async fn fetch_versions(state: &AppState, items: &[JobItem]) -> AppResult<Vec<ContentVersion>> {
    let mut out = Vec::new();
    let mr: Vec<String> = items.iter().filter(|i| i.source == "modrinth").map(|i| i.version_id.clone()).collect();
    if !mr.is_empty() {
        out.extend(modrinth::Modrinth::new(state.client()).versions_by_ids(&mr).await?);
    }
    let cf: Vec<u64> = items.iter().filter(|i| i.source == "curseforge").filter_map(|i| i.version_id.parse().ok()).collect();
    if !cf.is_empty() {
        let c = curseforge::CurseForge::new(state.client(), curseforge::api_key()?)?;
        out.extend(c.files(&cf).await?);
    }
    Ok(out)
}

pub async fn run_job(ctx: Arc<JobCtx>, state: Arc<AppState>, params: serde_json::Value) -> AppResult<()> {
    let p: JobParams = serde_json::from_value(params)?;
    let inst = instance::get(&state.db, &p.instance_id)?;
    state.ensure_not_running(&inst.id)?;
    ctx.phase("获取文件信息");
    let versions = fetch_versions(&state, &p.items).await?;
    let staging = state.paths.tmp_dir().join(format!("content-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&staging)?;
    let r = install_versions(&ctx, &state, &inst, &p.items, &versions, &staging).await;
    let _ = std::fs::remove_dir_all(&staging);
    state.emit("content://changed", &inst.id);
    r
}

pub async fn run_update_job(ctx: Arc<JobCtx>, state: Arc<AppState>, params: serde_json::Value) -> AppResult<()> {
    run_job(ctx, state, params).await
}

async fn install_versions(
    ctx: &JobCtx,
    state: &AppState,
    inst: &Instance,
    items: &[JobItem],
    versions: &[ContentVersion],
    staging: &std::path::Path,
) -> AppResult<()> {
    let mut planned = Vec::new();
    let mut files = Vec::new();
    for it in items {
        let v = versions
            .iter()
            .find(|v| v.id == it.version_id)
            .ok_or_else(|| AppError::not_found(format!("找不到 {} 的版本信息", it.title)))?;
        let f = v.primary_file().ok_or_else(|| AppError::new("invalid_meta", format!("{} 没有可下载的文件", it.title)))?;
        let url = f.url.clone().ok_or_else(|| {
            AppError::new("manual_download", format!("{} 的作者不允许第三方启动器下载，请到官网手动下载后拖入启动器", it.title))
        })?;
        if !crate::net::is_safe_download_url(&url) {
            return Err(AppError::new("invalid_meta", "内容下载地址不安全").with_detail(&url));
        }
        let name = safe_file_name(&f.file_name)?.to_string();
        let mut spec = FileSpec::new(url, staging.join(&name)).size(Some(f.size));
        spec.hash = f.sha512.clone().map(Hash::Sha512).or_else(|| f.sha1.clone().map(Hash::sha1));
        files.push(spec);
        planned.push((it.clone(), v.clone(), f.clone(), name));
    }
    ctx.phase("下载内容");
    ctx.download(files).await?;
    ctx.installing("安装到实例");
    state.ensure_not_running(&inst.id)?;
    let existing = local::scan(&state.db, &state.paths, inst, "mod").unwrap_or_default();
    for (it, v, f, name) in planned {
        let dir = local::folder(&state.paths, inst, &it.kind)?;
        std::fs::create_dir_all(&dir)?;
        let recs: Vec<Installed> = if it.kind == "mod" { existing.clone() } else { local::scan(&state.db, &state.paths, inst, &it.kind)? };
        // replace the currently installed version of the same project
        if let Some(old) = recs.iter().find(|r| r.project_id.as_deref() == Some(it.project_id.as_str())) {
            local::archive_for_rollback(&state.db, &state.paths, inst, old)?;
        }
        // an unrelated file with the same name: keep it as a backup, never silently overwrite
        if let Some(clash) = recs.iter().find(|r| r.file_name == name && r.project_id.as_deref() != Some(it.project_id.as_str())) {
            local::archive_for_rollback(&state.db, &state.paths, inst, clash)?;
        }
        let dest = dir.join(&name);
        std::fs::rename(staging.join(&name), &dest)?;
        local::insert(
            &state.db,
            &Installed {
                id: 0,
                instance_id: inst.id.clone(),
                kind: it.kind.clone(),
                file_name: name,
                enabled: true,
                source: it.source.clone(),
                project_id: Some(it.project_id.clone()),
                version_id: Some(v.id.clone()),
                version_number: Some(v.version_number.clone()),
                title: Some(it.title.clone()),
                sha1: f.sha1.clone(),
                sha512: f.sha512.clone(),
                size: Some(f.size as i64),
                client_side: it.client_side.clone(),
                dependency_of: it.dependency_of.clone(),
                installed_at: crate::db::now(),
                is_dir: false,
            },
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Shader runtime detection
// ---------------------------------------------------------------------------

pub const IRIS: &str = "YL57xq9U";
pub const OCULUS: &str = "GchcoXML";
pub const SODIUM: &str = "AANobbMI";
pub const FABRIC_API: &str = "P7dR8mSH";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderRuntime {
    /// `iris` | `oculus` | `optifine` | none
    pub installed: Option<String>,
    /// Loader names to filter shader pack versions by.
    pub shader_loaders: Vec<String>,
    /// Suggested runtime project (Modrinth id + title) when none is installed.
    pub suggestion: Option<(String, String)>,
    pub note: String,
}

/// Determine which shader runtime an instance has. Only DB records identified by
/// project id count as installed; file-name guesses are reported as a note.
pub async fn shader_runtime(state: &AppState, inst: &Instance) -> AppResult<ShaderRuntime> {
    let mods = local::scan(&state.db, &state.paths, inst, "mod")?;
    let has = |id: &str| mods.iter().any(|m| m.enabled && m.project_id.as_deref() == Some(id));
    if has(IRIS) {
        return Ok(ShaderRuntime { installed: Some("iris".into()), shader_loaders: vec!["iris".into()], suggestion: None, note: "已安装 Iris，在游戏内“视频设置 → 光影包”中选择光影即可启用".into() });
    }
    if has(OCULUS) {
        return Ok(ShaderRuntime { installed: Some("oculus".into()), shader_loaders: vec!["iris".into()], suggestion: None, note: "已安装 Oculus（兼容 Iris 光影），在游戏内“视频设置 → 光影包”中启用".into() });
    }
    if inst.optifine.is_some() {
        return Ok(ShaderRuntime { installed: Some("optifine".into()), shader_loaders: vec!["optifine".into()], suggestion: None, note: "已安装 OptiFine，在游戏内“视频设置 → 光影”中启用".into() });
    }
    let guessed = mods.iter().any(|m| {
        let n = m.file_name.to_lowercase();
        m.project_id.is_none() && (n.contains("iris") || n.contains("oculus") || n.contains("optifine"))
    });
    let mr = modrinth::Modrinth::new(state.client());
    let candidate = match inst.loader.as_str() {
        "fabric" | "neoforge" => Some((IRIS, "Iris Shaders")),
        "forge" => Some((OCULUS, "Oculus")),
        _ => None,
    };
    let mut suggestion = None;
    let mut note;
    if let Some((pid, title)) = candidate {
        let f = VersionFilter { game_version: Some(inst.mc_version.clone()), loaders: compatible_mod_loaders(&inst.loader, &inst.mc_version) };
        match mr.versions(pid, &f).await {
            Ok(v) if !v.is_empty() => {
                suggestion = Some((pid.to_string(), title.to_string()));
                note = format!("当前实例没有光影运行环境，建议安装 {title}（Modrinth 上有兼容 {} 的版本）", inst.mc_version);
            }
            Ok(_) => note = format!("{title} 没有兼容 {} / {} 的版本，当前实例可能无法使用光影", inst.mc_version, crate::meta::loaders::loader_display(&inst.loader)),
            Err(e) => note = format!("无法检查光影运行环境：{}", e.message),
        }
    } else {
        note = "原版实例无法加载光影包。可安装 Fabric + Iris，或使用 OptiFine".into();
    }
    if guessed {
        note.push_str("。注意：mods 中有疑似光影模组的本地文件，但无法可靠识别，请使用“识别本地文件”确认");
    }
    Ok(ShaderRuntime { installed: None, shader_loaders: vec![], suggestion, note })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_name_safety() {
        assert!(safe_file_name("sodium-1.0.jar").is_ok());
        assert!(safe_file_name("../evil.jar").is_err());
        assert!(safe_file_name("a/b.jar").is_err());
        assert!(safe_file_name("C:evil").is_err());
        assert!(safe_file_name(".hidden").is_err());
    }
}
