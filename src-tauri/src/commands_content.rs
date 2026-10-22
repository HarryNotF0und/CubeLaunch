//! Commands for content, modpacks, transfers, OptiFine and cache maintenance.

use crate::content::{
    self, ContentSource, Project, SearchQuery, SearchResult, VersionFilter, local, resolver,
};
use crate::error::{AppError, AppResult};
use crate::instance::{self, CopyOptions, Instance};
use crate::modpack;
use crate::state::AppState;
use crate::transfer;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tauri::State;

type S<'a> = State<'a, Arc<AppState>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dependency_refs_exclude_disabled_content() {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(crate::paths::Paths::new(temp.path())).unwrap();
        let inst = instance::create(
            &state.db,
            &state.paths,
            &instance::NewInstance {
                name: "fixture".into(),
                mc_version: "1.21.1".into(),
                loader: "fabric".into(),
                loader_version: Some("0.16.0".into()),
                group: None,
                icon: None,
            },
        )
        .unwrap();
        let mods = state.paths.game_dir(&inst.dir_name).join("mods");
        std::fs::write(mods.join("enabled.jar"), b"a").unwrap();
        std::fs::write(mods.join("disabled.jar.disabled"), b"b").unwrap();
        for mut record in local::scan(&state.db, &state.paths, &inst, "mod").unwrap() {
            record.project_id = Some(record.file_name.clone());
            local::insert(&state.db, &record).unwrap();
        }
        let refs = installed_refs(&state, &inst).unwrap();
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].project_id, "enabled.jar");
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    pub modrinth: bool,
    pub curseforge: bool,
    pub curseforge_message: Option<String>,
}

#[tauri::command]
pub fn content_sources() -> SourceStatus {
    let cf = content::curseforge::api_key();
    SourceStatus {
        modrinth: true,
        curseforge_message: cf.as_ref().err().map(|e| e.message.clone()),
        curseforge: cf.is_ok(),
    }
}

#[tauri::command(async)]
pub fn set_curseforge_key(key: Option<String>) -> AppResult<()> {
    content::curseforge::set_api_key(key.as_deref())
}

#[tauri::command]
pub async fn content_search(
    state: S<'_>,
    source: String,
    query: SearchQuery,
) -> AppResult<SearchResult> {
    content::source(&state, &source)?.search(&query).await
}

#[tauri::command]
pub async fn content_project(state: S<'_>, source: String, id: String) -> AppResult<Project> {
    content::source(&state, &source)?.project(&id).await
}

#[tauri::command]
pub async fn content_categories(state: S<'_>) -> AppResult<Vec<(String, String)>> {
    content::modrinth::Modrinth::new(state.client())
        .categories()
        .await
}

/// Versions of a project. With `instance_id` the list is filtered to that instance
/// (unless `all` is set, which the UI uses for an explicit "show incompatible" toggle).
#[tauri::command]
pub async fn content_versions(
    state: S<'_>,
    source: String,
    project_id: String,
    kind: String,
    instance_id: Option<String>,
    all: bool,
) -> AppResult<Vec<content::ContentVersion>> {
    let src = content::source(&state, &source)?;
    let filter = match (&instance_id, all) {
        (Some(id), false) => {
            let inst = instance::get(&state.db, id)?;
            let sl = if kind == "shader" {
                content::install::shader_runtime(&state, &inst)
                    .await?
                    .shader_loaders
            } else {
                vec![]
            };
            content::filter_for(&kind, &inst, &sl)?
        }
        _ => VersionFilter::default(),
    };
    let mut v = src.versions(&project_id, &filter).await?;
    v.sort_by(|a, b| b.date_published.cmp(&a.date_published));
    Ok(v)
}

fn installed_refs(state: &AppState, inst: &Instance) -> AppResult<Vec<resolver::InstalledRef>> {
    let mut out = Vec::new();
    for k in ["mod", "shader", "resourcepack"] {
        for r in local::scan(&state.db, &state.paths, inst, k)? {
            if !r.enabled {
                continue;
            }
            if let Some(p) = r.project_id {
                out.push(resolver::InstalledRef {
                    project_id: p,
                    file_name: r.file_name,
                    version_id: r.version_id,
                });
            }
        }
    }
    Ok(out)
}

/// Resolve what installing a project into an instance would do (shown before confirming).
#[tauri::command]
pub async fn plan_install(
    state: S<'_>,
    source: String,
    instance_id: String,
    project_id: String,
    version_id: Option<String>,
    kind: String,
) -> AppResult<resolver::InstallPlan> {
    let inst = instance::get(&state.db, &instance_id)?;
    if kind == "modpack" {
        return Err(AppError::invalid("整合包请使用“安装为新实例”"));
    }
    let sl = if kind == "shader" {
        content::install::shader_runtime(&state, &inst)
            .await?
            .shader_loaders
    } else {
        vec![]
    };
    let filter = content::filter_for(&kind, &inst, &sl)?;
    let src = content::source(&state, &source)?;
    let installed = installed_refs(&state, &inst)?;
    let mut plan = resolver::plan(
        src.as_ref(),
        &installed,
        &filter,
        resolver::Request {
            project_id,
            version_id,
            kind: kind.clone(),
        },
        true,
    )
    .await?;
    if kind == "shader" {
        let rt = content::install::shader_runtime(&state, &inst).await?;
        if rt.installed.is_none() {
            plan.warnings.push(rt.note);
        }
    }
    Ok(plan)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmItem {
    pub project_id: String,
    pub version_id: String,
    pub kind: String,
    pub title: String,
    pub reason: String,
    pub client_side: Option<String>,
}

#[tauri::command(async)]
pub fn install_content(
    state: S,
    source: String,
    instance_id: String,
    items: Vec<ConfirmItem>,
) -> AppResult<String> {
    let inst = instance::get(&state.db, &instance_id)?;
    state.ensure_not_running(&inst.id)?;
    if items.is_empty() {
        return Err(AppError::invalid("没有要安装的内容"));
    }
    for i in &items {
        content::folder_for(&i.kind)?;
    }
    let title = if items.len() == 1 {
        format!("安装 {} 到 {}", items[0].title, inst.name)
    } else {
        format!("安装 {} 项内容到 {}", items.len(), inst.name)
    };
    let job_items: Vec<content::install::JobItem> = items
        .into_iter()
        .map(|i| content::install::JobItem {
            source: source.clone(),
            project_id: i.project_id,
            version_id: i.version_id,
            kind: i.kind,
            dependency_of: if i.reason == "requested" {
                None
            } else {
                Some(i.reason)
            },
            title: i.title,
            client_side: i.client_side,
        })
        .collect();
    state.jobs.submit(
        "install_content",
        &title,
        Some(&inst.id),
        json!({"instanceId": inst.id, "items": job_items}),
    )
}

#[tauri::command]
pub async fn list_content(
    state: S<'_>,
    instance_id: String,
    kind: String,
) -> AppResult<Vec<local::Installed>> {
    state
        .inner()
        .blocking(move |st| {
            let inst = instance::get(&st.db, &instance_id)?;
            local::scan(&st.db, &st.paths, &inst, &kind)
        })
        .await
}

#[tauri::command(async)]
pub fn set_content_enabled(
    state: S,
    instance_id: String,
    ids: Vec<i64>,
    enabled: bool,
) -> AppResult<()> {
    let inst = instance::get(&state.db, &instance_id)?;
    state.ensure_not_running(&inst.id)?;
    for id in ids {
        local::set_enabled(&state.db, &state.paths, &inst, id, enabled)?;
    }
    Ok(())
}

#[tauri::command(async)]
pub fn remove_content(state: S, instance_id: String, ids: Vec<i64>) -> AppResult<()> {
    let inst = instance::get(&state.db, &instance_id)?;
    state.ensure_not_running(&inst.id)?;
    for id in ids {
        local::remove(&state.db, &state.paths, &inst, id)?;
    }
    Ok(())
}

/// Identify local files on Modrinth by exact SHA-1 match.
#[tauri::command]
pub async fn identify_content(state: S<'_>, instance_id: String) -> AppResult<usize> {
    let inst = instance::get(&state.db, &instance_id)?;
    let mr = content::modrinth::Modrinth::new(state.client());
    let mut n = 0;
    for kind in ["mod", "resourcepack", "shader"] {
        let recs: Vec<local::Installed> = local::scan(&state.db, &state.paths, &inst, kind)?
            .into_iter()
            .filter(|r| r.source == "local" && r.sha1.is_some())
            .collect();
        let hashes: Vec<String> = recs.iter().filter_map(|r| r.sha1.clone()).collect();
        let found = mr.versions_by_hash(&hashes).await?;
        let ids: Vec<String> = found
            .values()
            .map(|v| v.project_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let projects = if ids.is_empty() {
            vec![]
        } else {
            mr.projects(&ids).await?
        };
        for r in recs {
            let Some(v) = r.sha1.as_ref().and_then(|h| found.get(h)) else {
                continue;
            };
            let p = projects.iter().find(|p| p.id == v.project_id);
            let mut u = r.clone();
            u.source = "modrinth".into();
            u.project_id = Some(v.project_id.clone());
            u.version_id = Some(v.id.clone());
            u.version_number = Some(v.version_number.clone());
            u.title = p.map(|p| p.title.clone());
            u.client_side = p.map(|p| p.client_side.clone());
            u.sha512 = v
                .files
                .iter()
                .find(|f| f.sha1 == r.sha1)
                .and_then(|f| f.sha512.clone());
            local::insert(&state.db, &u)?;
            n += 1;
        }
    }
    Ok(n)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub content_id: i64,
    pub title: String,
    pub kind: String,
    pub current: Option<String>,
    pub latest: String,
    pub version_id: String,
    pub project_id: String,
    pub version_type: String,
}

#[tauri::command]
pub async fn check_updates(state: S<'_>, instance_id: String) -> AppResult<Vec<UpdateInfo>> {
    let inst = instance::get(&state.db, &instance_id)?;
    let mr = content::modrinth::Modrinth::new(state.client());
    let mut out = Vec::new();
    for kind in ["mod", "resourcepack", "shader"] {
        let recs: Vec<local::Installed> = local::scan(&state.db, &state.paths, &inst, kind)?
            .into_iter()
            .filter(|r| r.source == "modrinth" && r.sha1.is_some())
            .collect();
        if recs.is_empty() {
            continue;
        }
        let loaders = match kind {
            "mod" => content::compatible_mod_loaders(&inst.loader, &inst.mc_version),
            "shader" => {
                content::install::shader_runtime(&state, &inst)
                    .await?
                    .shader_loaders
            }
            _ => vec!["minecraft".into()],
        };
        let hashes: Vec<String> = recs.iter().filter_map(|r| r.sha1.clone()).collect();
        let upd = mr
            .updates_by_hash(&hashes, &loaders, std::slice::from_ref(&inst.mc_version))
            .await?;
        for r in recs {
            let Some(v) = r.sha1.as_ref().and_then(|h| upd.get(h)) else {
                continue;
            };
            if Some(&v.id) != r.version_id.as_ref() && v.files.iter().all(|f| f.sha1 != r.sha1) {
                out.push(UpdateInfo {
                    content_id: r.id,
                    title: r.title.clone().unwrap_or(r.file_name.clone()),
                    kind: kind.into(),
                    current: r.version_number.clone(),
                    latest: v.version_number.clone(),
                    version_id: v.id.clone(),
                    project_id: v.project_id.clone(),
                    version_type: v.version_type.clone(),
                });
            }
        }
    }
    Ok(out)
}

#[tauri::command(async)]
pub fn content_history(
    state: S,
    instance_id: String,
    project_id: String,
) -> AppResult<Vec<local::HistoryEntry>> {
    local::history(&state.db, &instance_id, &project_id)
}

#[tauri::command(async)]
pub fn rollback_content(state: S, instance_id: String, history_id: i64) -> AppResult<()> {
    let inst = instance::get(&state.db, &instance_id)?;
    state.ensure_not_running(&inst.id)?;
    local::rollback(&state.db, &state.paths, &inst, history_id)
}

#[tauri::command]
pub async fn shader_runtime(
    state: S<'_>,
    instance_id: String,
) -> AppResult<content::install::ShaderRuntime> {
    let inst = instance::get(&state.db, &instance_id)?;
    content::install::shader_runtime(&state, &inst).await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityReport {
    pub files_ok: bool,
    pub files_message: Option<String>,
    pub missing_dependencies: Vec<String>,
    pub duplicate_mods: Vec<String>,
    pub wrong_loader: Vec<String>,
    /// Version constraints declared inside the mod jars that are not met.
    pub declared_conflicts: Vec<String>,
    pub manual_downloads: Vec<modpack::ManualFile>,
}

/// Instance health: game files present, Modrinth-identified mods' required deps
/// installed, duplicates, and leftover manual-download items from imports.
#[tauri::command]
pub async fn check_integrity(state: S<'_>, instance_id: String) -> AppResult<IntegrityReport> {
    let inst = instance::get(&state.db, &instance_id)?;
    let (files_ok, files_message) = match inst
        .version_id
        .as_ref()
        .map(|v| crate::install::resolve_version(&state.paths, v))
    {
        Some(Ok(v)) => match crate::install::verify_libraries_present(&state.paths, &v) {
            Ok(()) => (true, None),
            Err(e) => (false, Some(e.message)),
        },
        Some(Err(e)) => (false, Some(e.message)),
        None => (false, Some("实例尚未安装完成".into())),
    };
    let mods = local::scan(&state.db, &state.paths, &inst, "mod")?;
    let mut missing = Vec::new();
    let mut wrong = Vec::new();
    let ids: Vec<String> = mods
        .iter()
        .filter(|m| m.enabled && m.source == "modrinth")
        .filter_map(|m| m.version_id.clone())
        .collect();
    if !ids.is_empty() {
        let mr = content::modrinth::Modrinth::new(state.client());
        let versions = mr.versions_by_ids(&ids).await?;
        let have: HashSet<String> = mods
            .iter()
            .filter(|m| m.enabled)
            .filter_map(|m| m.project_id.clone())
            .collect();
        let mut need: Vec<(String, String)> = Vec::new();
        let ok_loaders = content::compatible_mod_loaders(&inst.loader, &inst.mc_version);
        for v in &versions {
            let title = mods
                .iter()
                .find(|m| m.version_id.as_ref() == Some(&v.id))
                .and_then(|m| m.title.clone())
                .unwrap_or(v.name.clone());
            if !v.loaders.iter().any(|l| ok_loaders.contains(l)) {
                wrong.push(format!("{title}（支持 {}）", v.loaders.join("、")));
            }
            for d in &v.dependencies {
                if d.kind == "required"
                    && let Some(p) = &d.project_id
                    && !have.contains(p)
                {
                    need.push((p.clone(), title.clone()));
                }
            }
        }
        if !need.is_empty() {
            let pids: Vec<String> = need
                .iter()
                .map(|(p, _)| p.clone())
                .collect::<HashSet<_>>()
                .into_iter()
                .collect();
            let ps = mr.projects(&pids).await.unwrap_or_default();
            for (p, by) in need {
                let name = ps
                    .iter()
                    .find(|x| x.id == p)
                    .map(|x| x.title.clone())
                    .unwrap_or(p.clone());
                missing.push(format!("{by} 需要 {name}"));
            }
        }
    }
    let mut seen = std::collections::HashMap::new();
    let mut dups = Vec::new();
    for m in mods.iter().filter(|m| m.enabled) {
        if let Some(p) = &m.project_id
            && let Some(prev) = seen.insert(p.clone(), m.file_name.clone())
        {
            dups.push(format!("{prev} 与 {}", m.file_name));
        }
    }
    let mods_dir = local::folder(&state.paths, &inst, "mod")?;
    let metas: Vec<content::modmeta::ModMeta> = mods
        .iter()
        .filter(|m| m.enabled)
        .flat_map(|m| content::modmeta::read_jar(&mods_dir.join(&m.file_name)))
        .collect();
    let declared: Vec<String> = content::modmeta::check(&metas, &content::install::builtins(&inst))
        .iter()
        .map(|v| v.describe())
        .collect();
    Ok(IntegrityReport {
        files_ok,
        files_message,
        missing_dependencies: missing,
        duplicate_mods: dups,
        wrong_loader: wrong,
        declared_conflicts: declared,
        manual_downloads: modpack::manual_files(&state, &inst),
    })
}

/// Install required dependencies that are missing (Modrinth-identified mods only).
#[tauri::command]
pub async fn fix_dependencies(state: S<'_>, instance_id: String) -> AppResult<Option<String>> {
    let inst = instance::get(&state.db, &instance_id)?;
    let mods = local::scan(&state.db, &state.paths, &inst, "mod")?;
    let mr = content::modrinth::Modrinth::new(state.client());
    let ids: Vec<String> = mods
        .iter()
        .filter(|m| m.enabled && m.source == "modrinth")
        .filter_map(|m| m.version_id.clone())
        .collect();
    let versions = mr.versions_by_ids(&ids).await?;
    let have: std::collections::HashMap<String, Option<String>> = mods
        .iter()
        .filter(|m| m.enabled)
        .filter_map(|m| m.project_id.clone().map(|p| (p, m.version_id.clone())))
        .collect();
    let filter = content::filter_for("mod", &inst, &[])?;
    let installed = installed_refs(&state, &inst)?;
    let mut items: Vec<content::install::JobItem> = Vec::new();
    let mut seen = HashSet::new();
    for v in &versions {
        for d in v.dependencies.iter().filter(|d| d.kind == "required") {
            let Some(p) = &d.project_id else { continue };
            if have
                .get(p)
                .is_some_and(|v| d.version_id.is_none() || *v == d.version_id)
                || !seen.insert(p.clone())
            {
                continue;
            }
            let plan = resolver::plan(
                &mr,
                &installed,
                &filter,
                resolver::Request {
                    project_id: p.clone(),
                    version_id: d.version_id.clone(),
                    kind: "mod".into(),
                },
                true,
            )
            .await?;
            if !plan.conflicts.is_empty() || !plan.unresolved.is_empty() {
                return Err(AppError::new(
                    "dependency_conflict",
                    plan.conflicts
                        .iter()
                        .chain(&plan.unresolved)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("；"),
                ));
            }
            for it in plan.items {
                if seen.insert(it.project_id.clone()) || it.project_id == *p {
                    items.push(content::install::JobItem {
                        source: "modrinth".into(),
                        project_id: it.project_id,
                        version_id: it.version.id,
                        kind: "mod".into(),
                        title: it.title,
                        dependency_of: Some(v.name.clone()),
                        client_side: Some(it.client_side),
                    });
                }
            }
        }
    }
    if items.is_empty() {
        return Ok(None);
    }
    Ok(Some(state.jobs.submit(
        "install_content",
        &format!("修复 {} 的依赖", inst.name),
        Some(&inst.id),
        json!({"instanceId": inst.id, "items": items}),
    )?))
}

/// Import local files (drag & drop) into an instance folder.
#[tauri::command]
pub async fn import_files(
    state: S<'_>,
    instance_id: String,
    kind: String,
    paths: Vec<String>,
) -> AppResult<usize> {
    state
        .inner()
        .blocking(move |state| {
            let inst = instance::get(&state.db, &instance_id)?;
            let _guard = state.begin_instance_operation(&inst.id)?;
            state.ensure_no_active_job(&inst.id)?;
            let dir = local::folder(&state.paths, &inst, &kind)?;
            std::fs::create_dir_all(&dir)?;
            let mut n = 0;
            for p in paths {
                let src = PathBuf::from(&p);
                let Some(name) = src.file_name().map(|n| n.to_string_lossy().to_string()) else {
                    continue;
                };
                let lower = name.to_lowercase();
                let ok = match kind.as_str() {
                    "mod" => lower.ends_with(".jar"),
                    _ => lower.ends_with(".zip"),
                };
                if !ok {
                    return Err(AppError::invalid(format!(
                        "{name} 不是可识别的{}",
                        if kind == "mod" {
                            "模组（.jar）"
                        } else {
                            "资源包/光影包（.zip）"
                        }
                    )));
                }
                if local::file_exists(&dir, &name) {
                    return Err(AppError::new("conflict", format!("{name} 已存在于实例中")));
                }
                std::fs::copy(&src, dir.join(&name))?;
                n += 1;
            }
            local::scan(&state.db, &state.paths, &inst, &kind)?;
            Ok(n)
        })
        .await
}

/// Guess what a dropped file is: `mod` | `resourcepack` | `shader` | `modpack` | `instance`.
#[tauri::command(async)]
pub fn classify_file(path: String) -> AppResult<String> {
    let p = Path::new(&path);
    let lower = path.to_lowercase();
    if lower.ends_with(".mrpack") {
        return Ok("modpack".into());
    }
    if lower.ends_with(".jar") {
        return Ok("mod".into());
    }
    if lower.ends_with(".zip") {
        let entries = crate::archive::list_entries(p)?;
        if entries
            .iter()
            .any(|e| e == "manifest.json" || e == "modrinth.index.json")
        {
            return Ok("modpack".into());
        }
        if entries.iter().any(|e| e == "cubelaunch-instance.json") {
            return Ok("instance".into());
        }
        if entries.iter().any(|e| e.starts_with("shaders/")) {
            return Ok("shader".into());
        }
        if entries.iter().any(|e| e == "pack.mcmeta") {
            return Ok("resourcepack".into());
        }
    }
    Err(AppError::invalid("无法识别该文件类型"))
}

// ------------------------------------------------------------------ modpacks / transfer

#[tauri::command(async)]
pub fn inspect_modpack(path: String) -> AppResult<modpack::PackSummary> {
    modpack::inspect(Path::new(&path))
}

#[tauri::command(async)]
pub fn import_modpack(state: S, path: String, name: Option<String>) -> AppResult<Instance> {
    let st = state.inner().clone();
    let i = modpack::start_import(&st, Path::new(&path), name)?;
    st.emit("instances://changed", &i.id);
    Ok(i)
}

#[tauri::command]
pub async fn install_modrinth_modpack(
    state: S<'_>,
    version_id: String,
    name: Option<String>,
) -> AppResult<Instance> {
    let st = state.inner().clone();
    let i = modpack::start_import_modrinth(&st, &version_id, name).await?;
    st.emit("instances://changed", &i.id);
    Ok(i)
}

#[tauri::command]
pub async fn export_mrpack(
    state: S<'_>,
    instance_id: String,
    dest: String,
    options: modpack::ExportOptions,
) -> AppResult<usize> {
    let inst = instance::get(&state.db, &instance_id)?;
    modpack::export_mrpack(&state, &inst, Path::new(&dest), &options).await
}

#[tauri::command]
pub async fn export_instance(
    state: S<'_>,
    instance_id: String,
    dest: String,
    options: CopyOptions,
) -> AppResult<()> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let inst = instance::get(&st.db, &instance_id)?;
        transfer::export_instance(&st, &inst, Path::new(&dest), &options)
    })
    .await
    .map_err(|e| AppError::new("internal", "导出失败").with_detail(e))?
}

#[tauri::command]
pub async fn import_instance(
    state: S<'_>,
    path: String,
    name: Option<String>,
) -> AppResult<Instance> {
    let st = state.inner().clone();
    let inst = tokio::task::spawn_blocking({
        let st = st.clone();
        move || transfer::import_instance_zip(&st, Path::new(&path), name)
    })
    .await
    .map_err(|e| AppError::new("internal", "导入失败").with_detail(e))??;
    crate::commands::submit_install(&st, &inst, false)?;
    st.emit("instances://changed", &inst.id);
    Ok(inst)
}

#[tauri::command]
pub async fn scan_launchers(extra: Option<String>) -> AppResult<Vec<transfer::Candidate>> {
    tokio::task::spawn_blocking(move || transfer::scan_launchers(extra.as_deref().map(Path::new)))
        .await
        .map_err(|e| AppError::new("internal", "扫描失败").with_detail(e))
}

#[tauri::command]
pub async fn import_launcher_instance(
    state: S<'_>,
    candidate: transfer::Candidate,
    options: CopyOptions,
) -> AppResult<Instance> {
    let st = state.inner().clone();
    let roots = crate::reuse::roots_for(Path::new(&candidate.game_dir));
    let inst = tokio::task::spawn_blocking({
        let st = st.clone();
        move || transfer::import_candidate(&st, &candidate, &options)
    })
    .await
    .map_err(|e| AppError::new("internal", "导入失败").with_detail(e))??;
    // Game jar, libraries and assets the other launcher already has are reused, not downloaded.
    crate::commands::submit_install_reusing(&st, &inst, false, &roots)?;
    st.emit("instances://changed", &inst.id);
    Ok(inst)
}

// ------------------------------------------------------------------ OptiFine

#[tauri::command(async)]
pub fn inspect_optifine(path: String) -> AppResult<crate::optifine::OptiFineInfo> {
    crate::optifine::inspect(Path::new(&path))
}

#[tauri::command]
pub async fn install_optifine(
    state: S<'_>,
    instance_id: String,
    path: String,
) -> AppResult<String> {
    let st = state.inner().clone();
    let inst = instance::get(&st.db, &instance_id)?;
    st.ensure_no_active_job(&inst.id)?;
    // Patcher needs a Java compatible with the instance.
    let java = match inst
        .version_id
        .as_ref()
        .and_then(|v| crate::install::resolve_version(&st.paths, v).ok())
    {
        Some(v) => {
            let req = crate::install::java_requirement(&v, &inst);
            crate::java::select(
                &st.java_list(false).await,
                &req,
                &crate::meta::mojang::Env::current(),
                None,
            )
            .java
            .map(|j| j.path)
        }
        None => None,
    };
    let msg = tokio::task::spawn_blocking({
        let st = st.clone();
        let inst = inst.clone();
        move || crate::optifine::install(&st, &inst, Path::new(&path), java.as_deref())
    })
    .await
    .map_err(|e| AppError::new("internal", "安装失败").with_detail(e))??;
    if inst.loader == "vanilla" {
        // Until the OptiFine version is installed, don't launch plain vanilla under
        // an "OptiFine" label: a failed install leaves the instance needing repair.
        instance::set_version_state(&st.db, &inst.id, "pending", None)?;
        crate::commands::submit_install(&st, &instance::get(&st.db, &inst.id)?, false)?;
    }
    st.emit("instances://changed", &inst.id);
    Ok(msg)
}

#[tauri::command(async)]
pub fn uninstall_optifine(state: S, instance_id: String) -> AppResult<()> {
    let inst = instance::get(&state.db, &instance_id)?;
    crate::optifine::uninstall(&state, &inst)?;
    if inst.loader == "vanilla" {
        crate::instance::set_install_state(&state.db, &inst.id, "ready", Some(&inst.mc_version))?;
    }
    Ok(())
}

// ------------------------------------------------------------------ cache

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheStats {
    pub libraries_bytes: u64,
    pub assets_bytes: u64,
    pub versions_bytes: u64,
    pub runtimes_bytes: u64,
    pub temp_bytes: u64,
    pub instances_bytes: u64,
    pub unreferenced_versions: Vec<String>,
    pub unreferenced_libraries: usize,
    pub unreferenced_bytes: u64,
}

fn referenced(state: &AppState) -> AppResult<(HashSet<String>, HashSet<PathBuf>)> {
    let mut versions = HashSet::new();
    let mut libs = HashSet::new();
    let env = crate::meta::mojang::Env::current();
    for inst in instance::list(&state.db)? {
        versions.insert(inst.mc_version.clone());
        let Some(vid) = inst.version_id.clone() else {
            continue;
        };
        let mut id = Some(vid);
        while let Some(i) = id {
            versions.insert(i.clone());
            id = crate::install::read_version(&state.paths, &i)
                .ok()
                .and_then(|v| v.inherits_from);
        }
        // If any instance cannot be resolved we cannot know what it references:
        // refuse rather than risk deleting files it needs.
        let v =
            crate::install::resolve_version(&state.paths, inst.version_id.as_deref().unwrap_or(""))
                .map_err(|_| {
                    AppError::new(
                        "unsafe_cleanup",
                        format!(
                            "实例“{}”的版本信息无法读取，为避免误删，暂不清理未引用文件",
                            inst.name
                        ),
                    )
                })?;
        for l in &v.libraries {
            for r in crate::meta::mojang::resolve_library(l, &env) {
                libs.insert(state.paths.libraries_dir().join(&r.path));
            }
        }
    }
    Ok((versions, libs))
}

#[tauri::command]
pub async fn cache_stats(state: S<'_>) -> AppResult<CacheStats> {
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let p = &st.paths;
        let refs = referenced(&st).ok();
        let (versions, libs) = refs.clone().unwrap_or_default();
        let mut unref_versions = Vec::new();
        let mut unref_bytes = 0;
        if let (Some(_), Ok(rd)) = (&refs, std::fs::read_dir(p.versions_dir())) {
            for e in rd.filter_map(|e| e.ok()) {
                let n = e.file_name().to_string_lossy().to_string();
                if !versions.contains(&n) {
                    unref_bytes += instance::dir_size(&e.path());
                    unref_versions.push(n);
                }
            }
        }
        let mut unref_libs = 0;
        // Only count libraries when at least one instance is resolvable, to avoid
        // proposing to delete everything on a corrupt state.
        if !libs.is_empty() {
            for e in walkdir::WalkDir::new(p.libraries_dir())
                .into_iter()
                .filter_map(|e| e.ok())
                .filter(|e| e.file_type().is_file())
            {
                if !libs.contains(e.path()) {
                    unref_libs += 1;
                    unref_bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
                }
            }
        }
        Ok(CacheStats {
            libraries_bytes: instance::dir_size(&p.libraries_dir()),
            assets_bytes: instance::dir_size(&p.assets_dir()),
            versions_bytes: instance::dir_size(&p.versions_dir()),
            runtimes_bytes: instance::dir_size(&p.runtimes_dir()),
            temp_bytes: instance::dir_size(&p.tmp_dir())
                + instance::dir_size(&p.cache_dir().join("installers")),
            instances_bytes: instance::dir_size(&p.instances_dir()),
            unreferenced_versions: unref_versions,
            unreferenced_libraries: unref_libs,
            unreferenced_bytes: unref_bytes,
        })
    })
    .await
    .map_err(|e| AppError::new("internal", "统计失败").with_detail(e))?
}

/// Remove temp files and (optionally) shared files no instance references.
#[tauri::command]
pub async fn clean_cache(state: S<'_>, unreferenced: bool) -> AppResult<u64> {
    if state.any_running() {
        return Err(AppError::new(
            "game_running",
            "有游戏正在运行，请退出后再清理缓存",
        ));
    }
    if state.jobs.snapshots().iter().any(|j| j.state.is_active()) {
        return Err(AppError::new("busy", "有任务正在进行，请完成后再清理缓存"));
    }
    let st = state.inner().clone();
    tokio::task::spawn_blocking(move || {
        let p = &st.paths;
        let mut freed = instance::dir_size(&p.tmp_dir())
            + instance::dir_size(&p.cache_dir().join("installers"));
        let _ = std::fs::remove_dir_all(p.tmp_dir());
        let _ = std::fs::remove_dir_all(p.cache_dir().join("installers"));
        std::fs::create_dir_all(p.tmp_dir())?;
        if unreferenced {
            let (versions, libs) = referenced(&st)?;
            if let Ok(rd) = std::fs::read_dir(p.versions_dir()) {
                for e in rd.filter_map(|e| e.ok()) {
                    if !versions.contains(&e.file_name().to_string_lossy().to_string()) {
                        freed += instance::dir_size(&e.path());
                        let _ = std::fs::remove_dir_all(e.path());
                    }
                }
            }
            if !libs.is_empty() {
                for e in walkdir::WalkDir::new(p.libraries_dir())
                    .into_iter()
                    .filter_map(|e| e.ok())
                    .filter(|e| e.file_type().is_file())
                {
                    if !libs.contains(e.path()) {
                        freed += e.metadata().map(|m| m.len()).unwrap_or(0);
                        let _ = std::fs::remove_file(e.path());
                    }
                }
            }
        }
        Ok(freed)
    })
    .await
    .map_err(|e| AppError::new("internal", "清理失败").with_detail(e))?
}
