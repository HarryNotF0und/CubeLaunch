//! Content installation job: download confirmed versions to a staging folder with
//! hash verification, then move each file into the instance folder. Replaced files
//! are archived for rollback.

use super::local::{self, Installed};
use super::*;
use crate::download::{FileSpec, Hash};
use crate::instance::{self, Instance};
use crate::jobs::JobCtx;
use std::collections::HashMap;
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
    if n.is_empty()
        || n.contains('/')
        || n.contains('\\')
        || n.contains("..")
        || n.contains(':')
        || n.starts_with('.')
    {
        return Err(AppError::new("invalid_meta", "内容文件名不安全，已拒绝").with_detail(n));
    }
    Ok(n)
}

async fn fetch_versions(state: &AppState, items: &[JobItem]) -> AppResult<Vec<ContentVersion>> {
    let mut out = Vec::new();
    let mr: Vec<String> = items
        .iter()
        .filter(|i| i.source == "modrinth")
        .map(|i| i.version_id.clone())
        .collect();
    if !mr.is_empty() {
        out.extend(
            modrinth::Modrinth::new(state.client())
                .versions_by_ids(&mr)
                .await?,
        );
    }
    let cf: Vec<u64> = items
        .iter()
        .filter(|i| i.source == "curseforge")
        .filter_map(|i| i.version_id.parse().ok())
        .collect();
    if !cf.is_empty() {
        let c = curseforge::CurseForge::new(state.client(), curseforge::api_key()?)?;
        out.extend(c.files(&cf).await?);
    }
    Ok(out)
}

pub async fn run_job(
    ctx: Arc<JobCtx>,
    state: Arc<AppState>,
    params: serde_json::Value,
) -> AppResult<()> {
    let p: JobParams = serde_json::from_value(params)?;
    let inst = instance::get(&state.db, &p.instance_id)?;
    state.ensure_not_running(&inst.id)?;
    ctx.phase("获取文件信息");
    let versions = fetch_versions(&state, &p.items).await?;
    let staging = state
        .paths
        .tmp_dir()
        .join(format!("content-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&staging)?;
    let r = install_versions(&ctx, &state, &inst, &p.items, &versions, &staging).await;
    let _ = std::fs::remove_dir_all(&staging);
    state.emit("content://changed", &inst.id);
    r
}

pub async fn run_update_job(
    ctx: Arc<JobCtx>,
    state: Arc<AppState>,
    params: serde_json::Value,
) -> AppResult<()> {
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
    let mut planned: Vec<Planned> = Vec::new();
    let mut files = Vec::new();
    for it in items {
        let v = versions
            .iter()
            .find(|v| v.id == it.version_id)
            .ok_or_else(|| AppError::not_found(format!("找不到 {} 的版本信息", it.title)))?;
        let f = v.primary_file().ok_or_else(|| {
            AppError::new("invalid_meta", format!("{} 没有可下载的文件", it.title))
        })?;
        let url = f.url.clone().ok_or_else(|| {
            AppError::new(
                "manual_download",
                format!(
                    "{} 的作者不允许第三方启动器下载，请到官网手动下载后拖入启动器",
                    it.title
                ),
            )
        })?;
        if !crate::net::is_safe_download_url(&url) {
            return Err(AppError::new("invalid_meta", "内容下载地址不安全").with_detail(&url));
        }
        let name = safe_file_name(&f.file_name)?.to_string();
        let mut spec = FileSpec::new(url, staging.join(&name)).size(Some(f.size));
        spec.hash = f
            .sha512
            .clone()
            .map(Hash::Sha512)
            .or_else(|| f.sha1.clone().map(Hash::sha1));
        files.push(spec);
        planned.push((it.clone(), v.clone(), f.clone(), name));
    }
    ctx.phase("下载内容");
    ctx.download(files).await?;
    ctx.installing("检查模组声明的依赖版本");
    verify_declared_constraints(ctx, state, inst, &mut planned, staging).await?;
    ctx.installing("安装到实例");
    state.ensure_not_running(&inst.id)?;
    let existing = local::scan(&state.db, &state.paths, inst, "mod").unwrap_or_default();
    for (it, v, f, name) in planned {
        let dir = local::folder(&state.paths, inst, &it.kind)?;
        std::fs::create_dir_all(&dir)?;
        let recs: Vec<Installed> = if it.kind == "mod" {
            existing.clone()
        } else {
            local::scan(&state.db, &state.paths, inst, &it.kind)?
        };
        // replace the currently installed version of the same project
        if let Some(old) = recs
            .iter()
            .find(|r| r.project_id.as_deref() == Some(it.project_id.as_str()))
        {
            local::archive_for_rollback(&state.db, &state.paths, inst, old)?;
        }
        // an unrelated file with the same name: keep it as a backup, never silently overwrite
        if let Some(clash) = recs.iter().find(|r| {
            r.file_name == name && r.project_id.as_deref() != Some(it.project_id.as_str())
        }) {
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

pub fn builtins(inst: &Instance) -> super::modmeta::Builtins {
    super::modmeta::Builtins {
        minecraft: inst.mc_version.clone(),
        loader: inst.loader.clone(),
        loader_version: inst.loader_version.clone().unwrap_or_default(),
        java_major: 0,
    }
}

type Planned = (JobItem, ContentVersion, ContentFile, String);

/// Check the version constraints declared inside the downloaded jars against each
/// other and the instance's existing mods. When a planned dependency violates a
/// constraint, older versions of that dependency are tried (newest first). Nothing
/// is moved into the instance if a conflict remains.
async fn verify_declared_constraints(
    ctx: &JobCtx,
    state: &AppState,
    inst: &Instance,
    planned: &mut [Planned],
    staging: &std::path::Path,
) -> AppResult<()> {
    use super::modmeta::{self, ModMeta};
    if !planned.iter().any(|p| p.0.kind == "mod") {
        return Ok(());
    }
    let mods_dir = local::folder(&state.paths, inst, "mod")?;
    let replaced: Vec<String> = planned.iter().map(|p| p.0.project_id.clone()).collect();
    let mut existing: Vec<ModMeta> = Vec::new();
    for r in local::scan(&state.db, &state.paths, inst, "mod")? {
        if !r.enabled
            || r.project_id
                .as_ref()
                .map(|p| replaced.contains(p))
                .unwrap_or(false)
        {
            continue;
        }
        existing.extend(modmeta::read_jar(&mods_dir.join(&r.file_name)));
    }
    let b = builtins(inst);
    let staged_meta = |planned: &[Planned]| -> Vec<(usize, Vec<ModMeta>)> {
        planned
            .iter()
            .enumerate()
            .filter(|(_, p)| p.0.kind == "mod")
            .map(|(i, p)| (i, modmeta::read_jar(&staging.join(&p.3))))
            .collect()
    };
    let relevant = |metas: &[(usize, Vec<ModMeta>)],
                    all: &[ModMeta]|
     -> Vec<(modmeta::Violation, Option<usize>)> {
        let staged_ids: HashMap<String, usize> = metas
            .iter()
            .flat_map(|(i, ms)| ms.iter().map(move |m| (m.id.clone(), *i)))
            .collect();
        let staged_files: Vec<String> = metas
            .iter()
            .flat_map(|(_, ms)| ms.iter().map(|m| m.file.clone()))
            .collect();
        modmeta::check(all, &b)
            .into_iter()
            .filter_map(|v| {
                // the planned item to change: the dependency if staged, else the mod declaring it
                let target = staged_ids.get(&v.dep_id).copied().or_else(|| {
                    if staged_files.contains(&v.file) {
                        staged_ids.get(&v.mod_id).copied()
                    } else {
                        None
                    }
                });
                if target.is_some() || staged_files.contains(&v.file) {
                    Some((v, target))
                } else {
                    None
                }
            })
            .collect()
    };
    let mr = modrinth::Modrinth::new(state.client());
    let filter = filter_for("mod", inst, &[])?;
    let mut tried: std::collections::HashSet<String> = std::collections::HashSet::new();
    for _round in 0..4 {
        let metas = staged_meta(planned);
        let all: Vec<ModMeta> = existing
            .iter()
            .cloned()
            .chain(metas.iter().flat_map(|(_, m)| m.clone()))
            .collect();
        let issues = relevant(&metas, &all);
        if issues.is_empty() {
            return Ok(());
        }
        if issues.iter().any(|(v, _)| v.kind == "missing") {
            break; // Never accept a swap that introduces an unplanned required dependency.
        }
        // pick one planned item to swap: prefer a dependency (not the requested root)
        let Some((viol, Some(idx))) = issues
            .iter()
            .find(|(_, t)| {
                t.map(|i| planned[i].0.dependency_of.is_some())
                    .unwrap_or(false)
            })
            .cloned()
            .or_else(|| issues.first().cloned())
        else {
            break;
        };
        let item = planned[idx].0.clone();
        if planned.iter().any(|p| {
            p.0.source == item.source
                && p.1.dependencies.iter().any(|d| {
                    d.kind == "required"
                        && d.version_id.as_deref() == Some(item.version_id.as_str())
                })
        }) {
            break; // A declared exact platform dependency must never be silently downgraded.
        }
        if item.source != "modrinth" || !tried.insert(item.project_id.clone()) {
            break;
        }
        ctx.installing(format!(
            "为满足 {} 的要求，正在查找合适的 {} 版本",
            viol.mod_name, item.title
        ));
        let mut candidates = mr.versions(&item.project_id, &filter).await?;
        candidates.sort_by(|a, b| b.date_published.cmp(&a.date_published));
        let mut fixed = false;
        for cand in candidates
            .into_iter()
            .filter(|c| c.id != item.version_id)
            .take(10)
        {
            ctx.check()?;
            let Some(f) = cand.primary_file().cloned() else {
                continue;
            };
            let (Some(url), Ok(name)) = (
                f.url.clone(),
                safe_file_name(&f.file_name).map(String::from),
            ) else {
                continue;
            };
            let dest = staging.join("alt").join(&name);
            let mut spec = FileSpec::new(url, &dest).size(Some(f.size));
            spec.hash = f
                .sha512
                .clone()
                .map(Hash::Sha512)
                .or_else(|| f.sha1.clone().map(Hash::sha1));
            ctx.job
                .progress
                .total_bytes
                .fetch_add(f.size, std::sync::atomic::Ordering::Relaxed);
            ctx.engine()
                .download_one(&spec, &ctx.job.progress, &ctx.control())
                .await?;
            // test with the candidate in place (original stays staged until accepted)
            if planned.iter().any(|p| p.3 == name) {
                continue;
            }
            let mut trial = planned.to_vec();
            std::fs::rename(&dest, staging.join(&name))?;
            trial[idx].1 = cand.clone();
            trial[idx].2 = f.clone();
            trial[idx].3 = name.clone();
            trial[idx].0.version_id = cand.id.clone();
            let tm = staged_meta(&trial);
            let tall: Vec<ModMeta> = existing
                .iter()
                .cloned()
                .chain(tm.iter().flat_map(|(_, m)| m.clone()))
                .collect();
            let still = relevant(&tm, &tall)
                .into_iter()
                .any(|(_, t)| t == Some(idx));
            if still {
                let _ = std::fs::remove_file(staging.join(&name));
            } else {
                let _ = std::fs::remove_file(staging.join(&planned[idx].3));
                planned[idx] = trial[idx].clone();
                fixed = true;
                tracing::info!("constraint fix: {} -> {}", item.title, cand.version_number);
                break;
            }
        }
        if !fixed {
            break;
        }
    }
    let metas = staged_meta(planned);
    let all: Vec<ModMeta> = existing
        .iter()
        .cloned()
        .chain(metas.iter().flat_map(|(_, m)| m.clone()))
        .collect();
    let issues = relevant(&metas, &all);
    if issues.is_empty() {
        return Ok(());
    }
    Err(AppError::new(
        "constraint_conflict",
        format!(
            "模组声明的依赖版本不满足，已取消安装：{}",
            issues
                .iter()
                .map(|(v, _)| v.describe())
                .collect::<Vec<_>>()
                .join("；")
        ),
    ))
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
    let has = |id: &str| {
        mods.iter()
            .any(|m| m.enabled && m.project_id.as_deref() == Some(id))
    };
    if has(IRIS) {
        return Ok(ShaderRuntime {
            installed: Some("iris".into()),
            shader_loaders: vec!["iris".into()],
            suggestion: None,
            note: "已安装 Iris，在游戏内“视频设置 → 光影包”中选择光影即可启用".into(),
        });
    }
    if has(OCULUS) {
        return Ok(ShaderRuntime {
            installed: Some("oculus".into()),
            shader_loaders: vec!["iris".into()],
            suggestion: None,
            note: "已安装 Oculus（兼容 Iris 光影），在游戏内“视频设置 → 光影包”中启用".into(),
        });
    }
    if inst.optifine.is_some() {
        return Ok(ShaderRuntime {
            installed: Some("optifine".into()),
            shader_loaders: vec!["optifine".into()],
            suggestion: None,
            note: "已安装 OptiFine，在游戏内“视频设置 → 光影”中启用".into(),
        });
    }
    let guessed = mods.iter().any(|m| {
        let n = m.file_name.to_lowercase();
        m.project_id.is_none()
            && (n.contains("iris") || n.contains("oculus") || n.contains("optifine"))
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
        let f = VersionFilter {
            game_version: Some(inst.mc_version.clone()),
            loaders: compatible_mod_loaders(&inst.loader, &inst.mc_version),
        };
        match mr.versions(pid, &f).await {
            Ok(v) if !v.is_empty() => {
                suggestion = Some((pid.to_string(), title.to_string()));
                note = format!(
                    "当前实例没有光影运行环境，建议安装 {title}（Modrinth 上有兼容 {} 的版本）",
                    inst.mc_version
                );
            }
            Ok(_) => {
                note = format!(
                    "{title} 没有兼容 {} / {} 的版本，当前实例可能无法使用光影",
                    inst.mc_version,
                    crate::meta::loaders::loader_display(&inst.loader)
                )
            }
            Err(e) => note = format!("无法检查光影运行环境：{}", e.message),
        }
    } else {
        note = "原版实例无法加载光影包。可安装 Fabric + Iris，或使用 OptiFine".into();
    }
    if guessed {
        note.push_str(
            "。注意：mods 中有疑似光影模组的本地文件，但无法可靠识别，请使用“识别本地文件”确认",
        );
    }
    Ok(ShaderRuntime {
        installed: None,
        shader_loaders: vec![],
        suggestion,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_mod(path: &std::path::Path, id: &str, depends: serde_json::Value) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        zip.start_file("fabric.mod.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(
            serde_json::to_string(
                &serde_json::json!({"schemaVersion":1,"id":id,"version":"1.0.0","depends":depends}),
            )
            .unwrap()
            .as_bytes(),
        )
        .unwrap();
        zip.finish().unwrap();
    }

    async fn install_case(
        loader: &str,
        kind: &str,
        missing_dependency: bool,
        exact_pin: bool,
    ) -> (
        tempfile::TempDir,
        Arc<AppState>,
        Instance,
        crate::jobs::JobSnapshot,
    ) {
        let temp = tempfile::tempdir().unwrap();
        let state = AppState::init(crate::paths::Paths::new(temp.path())).unwrap();
        let inst = instance::create(
            &state.db,
            &state.paths,
            &instance::NewInstance {
                name: "fixture".into(),
                mc_version: "1.21.1".into(),
                loader: loader.into(),
                loader_version: (loader != "vanilla").then(|| "0.16.0".into()),
                group: None,
                icon: None,
            },
        )
        .unwrap();
        let staging = temp.path().join("staging");
        std::fs::create_dir(&staging).unwrap();
        let name = if kind == "mod" { "a.jar" } else { "a.zip" };
        let path = staging.join(name);
        if kind == "mod" {
            write_mod(
                &path,
                "a",
                if missing_dependency {
                    serde_json::json!({"b":"*"})
                } else if exact_pin {
                    serde_json::json!({"b":">=2.0.0"})
                } else {
                    serde_json::json!({})
                },
            );
        } else {
            std::fs::write(&path, b"resource pack fixture").unwrap();
        }
        if missing_dependency {
            write_mod(
                &state
                    .paths
                    .game_dir(&inst.dir_name)
                    .join("mods/b.jar.disabled"),
                "b",
                serde_json::json!({}),
            );
        }
        let item = JobItem {
            source: "modrinth".into(),
            project_id: "a".into(),
            version_id: "v1".into(),
            kind: kind.into(),
            title: "A".into(),
            dependency_of: None,
            client_side: None,
        };
        let mut version = ContentVersion {
            source: "modrinth".into(),
            id: "v1".into(),
            project_id: "a".into(),
            name: "v1".into(),
            version_number: "1".into(),
            game_versions: vec!["1.21.1".into()],
            loaders: vec![],
            version_type: "release".into(),
            date_published: String::new(),
            downloads: 0,
            files: vec![ContentFile {
                url: Some("http://127.0.0.1:1/unused".into()),
                file_name: name.into(),
                size: std::fs::metadata(&path).unwrap().len(),
                primary: true,
                sha1: None,
                sha512: None,
            }],
            dependencies: vec![],
            changelog: None,
        };
        let mut items = vec![item];
        let mut versions = Vec::new();
        if exact_pin {
            version.dependencies.push(Dependency {
                project_id: Some("b".into()),
                version_id: Some("b1".into()),
                kind: "required".into(),
                file_name: None,
            });
            let dep_path = staging.join("b.jar");
            write_mod(&dep_path, "b", serde_json::json!({}));
            let mut dep = version.clone();
            dep.id = "b1".into();
            dep.project_id = "b".into();
            dep.dependencies.clear();
            dep.files[0].file_name = "b.jar".into();
            dep.files[0].size = std::fs::metadata(dep_path).unwrap().len();
            items.push(JobItem {
                project_id: "b".into(),
                version_id: "b1".into(),
                dependency_of: Some("A".into()),
                ..items[0].clone()
            });
            versions.push(dep);
        }
        versions.push(version);
        let weak = Arc::downgrade(&state);
        let target = inst.clone();
        state.jobs.set_factory(Arc::new(move |_, _| {
            let st = weak.upgrade().unwrap();
            let inst = target.clone();
            let staging = staging.clone();
            let items = items.clone();
            let versions = versions.clone();
            let runner: crate::jobs::Runner = Box::new(move |ctx| {
                Box::pin(async move {
                    install_versions(&ctx, &st, &inst, &items, &versions, &staging).await
                })
            });
            Ok(runner)
        }));
        let id = state
            .jobs
            .submit("fixture", "fixture", Some(&inst.id), serde_json::json!({}))
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while state.jobs.get(&id).unwrap().state().is_active() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let snapshot = state
            .jobs
            .snapshots()
            .into_iter()
            .find(|j| j.id == id)
            .unwrap();
        (temp, state, inst, snapshot)
    }

    #[tokio::test]
    async fn vanilla_resourcepack_and_shader_install_without_mod_loader() {
        for kind in ["resourcepack", "shader"] {
            let (_temp, state, inst, result) = install_case("vanilla", kind, false, false).await;
            assert_eq!(
                result.state,
                crate::jobs::JobState::Done,
                "{:?}",
                result.error
            );
            assert!(
                local::folder(&state.paths, &inst, kind)
                    .unwrap()
                    .join("a.zip")
                    .exists()
            );
        }
    }

    #[tokio::test]
    async fn disabled_required_mod_is_rejected_before_installing() {
        let (_temp, state, inst, result) = install_case("fabric", "mod", true, false).await;
        assert_eq!(result.error.unwrap().code, "constraint_conflict");
        let mods = state.paths.game_dir(&inst.dir_name).join("mods");
        assert!(!mods.join("a.jar").exists());
        assert!(mods.join("b.jar.disabled").exists());
    }

    #[tokio::test]
    async fn exact_dependency_pin_is_not_silently_replaced_during_constraint_fix() {
        let (_temp, state, inst, result) = install_case("fabric", "mod", false, true).await;
        assert_eq!(result.error.unwrap().code, "constraint_conflict");
        assert!(
            !state
                .paths
                .game_dir(&inst.dir_name)
                .join("mods/a.jar")
                .exists()
        );
    }

    #[test]
    fn file_name_safety() {
        assert!(safe_file_name("sodium-1.0.jar").is_ok());
        assert!(safe_file_name("../evil.jar").is_err());
        assert!(safe_file_name("a/b.jar").is_err());
        assert!(safe_file_name("C:evil").is_err());
        assert!(safe_file_name(".hidden").is_err());
    }
}
