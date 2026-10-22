//! Installation pipeline: vanilla files, Java runtime, Fabric / Forge / NeoForge.
//!
//! Forge and NeoForge are installed by reading the official installer jar
//! (`install_profile.json` + `version.json`), downloading the declared libraries,
//! extracting embedded `maven/` artifacts and running the declared client-side
//! processors with SHA-1 output verification — the same steps the official
//! installer performs, without its GUI.

use crate::archive;
use crate::download::FileSpec;
use crate::error::{AppError, AppResult, Context};
use crate::instance::{self, Instance};
use crate::java::{self, JavaInstall};
use crate::jobs::JobCtx;
use crate::meta::loaders;
use crate::meta::mojang::{self, AssetIndex, Env, Library, Manifest, VersionJson};
use crate::net;
use crate::paths::Paths;
use crate::state::AppState;
use serde::Deserialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub async fn manifest(state: &AppState, force: bool) -> AppResult<Manifest> {
    let ttl = if force {
        Duration::ZERO
    } else {
        Duration::from_secs(10 * 60)
    };
    net::cached_json(
        &state.client(),
        &state.paths.meta_cache_dir(),
        "version_manifest_v2",
        mojang::MANIFEST_URL,
        ttl,
    )
    .await
}

pub fn read_version(paths: &Paths, id: &str) -> AppResult<VersionJson> {
    let p = paths.version_json(id);
    let bytes = std::fs::read(&p)
        .map_err(|_| AppError::new("not_installed", format!("版本 {id} 尚未安装或文件缺失")))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| AppError::new("parse", format!("版本 {id} 的描述文件已损坏")).with_detail(e))
}

/// Read a version and merge its `inheritsFrom` chain (max depth 5).
pub fn resolve_version(paths: &Paths, id: &str) -> AppResult<VersionJson> {
    let mut v = read_version(paths, id)?;
    let mut depth = 0;
    while let Some(parent) = v.inherits_from.clone() {
        depth += 1;
        if depth > 5 {
            return Err(AppError::new("invalid_meta", "版本继承层级过深或存在循环"));
        }
        let p = read_version(paths, &parent)?;
        v = mojang::merge(&v, &p);
    }
    Ok(v)
}

fn write_json_atomic(path: &Path, bytes: &[u8]) -> AppResult<()> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = crate::download::part_path(path);
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Ensure the vanilla version JSON exists locally (verified against the manifest SHA-1).
pub async fn ensure_vanilla_json(
    ctx: &JobCtx,
    state: &AppState,
    mc: &str,
    local_roots: &[PathBuf],
) -> AppResult<VersionJson> {
    let path = state.paths.version_json(mc);
    if path.exists()
        && let Ok(v) = read_version(&state.paths, mc)
    {
        return Ok(v);
    }
    let m = manifest(state, false).await?;
    let entry = m
        .versions
        .iter()
        .find(|v| v.id == mc)
        .ok_or_else(|| AppError::not_found(format!("官方版本列表中没有 Minecraft {mc}")))?;
    let spec = FileSpec::new(entry.url.clone(), path).sha1(entry.sha1.as_deref());
    crate::reuse::fill(
        std::slice::from_ref(&spec),
        &state.paths.shared_dir(),
        local_roots,
    );
    ctx.download(vec![spec]).await?;
    read_version(&state.paths, mc)
}

/// Mojang Java runtime component for a Java major, if the version JSON doesn't say.
pub fn component_for_major(major: u32) -> &'static str {
    match major {
        0..=8 => "jre-legacy",
        9..=16 => "java-runtime-alpha",
        17 => "java-runtime-gamma",
        18..=21 => "java-runtime-delta",
        _ => "java-runtime-epsilon",
    }
}

pub fn java_requirement(v: &VersionJson, inst: &Instance) -> java::JavaRequirement {
    let major = mojang::required_java(v, &inst.mc_version);
    let comp = v
        .java_version
        .as_ref()
        .and_then(|j| j.component.clone())
        .unwrap_or_else(|| component_for_major(major).to_string());
    java::requirement(
        major,
        Some(comp),
        &inst.mc_version,
        &inst.loader,
        inst.optifine.is_some(),
    )
}

/// Pick a Java for the instance, downloading Mojang's runtime when nothing fits.
pub async fn ensure_java(
    ctx: &JobCtx,
    state: &AppState,
    req: &java::JavaRequirement,
    preferred: Option<&str>,
) -> AppResult<JavaInstall> {
    let env = Env::current();
    let list = state.java_list(false).await;
    let choice = java::select(&list, req, &env, preferred);
    if let Some(j) = choice.java
        && (java::is_compatible(&j, req) || preferred.is_some())
    {
        return Ok(j);
    }
    let comp = req
        .component
        .clone()
        .unwrap_or_else(|| component_for_major(req.required_major).into());
    ctx.phase(format!("下载 Java 运行时（{comp}）"));
    let plan = java::plan_runtime(&state.client(), &state.paths, &comp, &env).await?;
    ctx.download(plan.files.clone()).await?;
    java::finish_runtime(&plan)?;
    state.invalidate_java();
    let exe = java::runtime_java_exe(&plan.dir).ctx("Java 运行时安装后找不到 java 可执行文件")?;
    java::probe(&exe, "managed").ctx("无法识别下载的 Java 运行时")
}

/// Files needed to launch a resolved version.
pub fn plan_version_files(
    paths: &Paths,
    v: &VersionJson,
    mc: &str,
    verify: bool,
) -> AppResult<Vec<FileSpec>> {
    let env = Env::current();
    let mut files = Vec::new();
    if let Some(client) = v.downloads.as_ref().and_then(|d| d.get("client")) {
        files.push(
            FileSpec::new(client.url.clone(), paths.version_jar(mc))
                .sha1(client.sha1.as_deref())
                .size(client.size),
        );
    }
    for lib in &v.libraries {
        for r in mojang::resolve_library(lib, &env) {
            if r.url.is_empty() {
                continue; // generated by loader installer
            }
            if !net::is_safe_download_url(&r.url) && !r.url.starts_with("http://") {
                return Err(AppError::new("invalid_meta", "库文件下载地址无效").with_detail(&r.url));
            }
            let url = r.url.replacen(
                "http://files.minecraftforge.net/maven/",
                "https://maven.minecraftforge.net/",
                1,
            );
            let dest =
                crate::paths::safe_join(&paths.libraries_dir(), &r.path).ok_or_else(|| {
                    AppError::new("invalid_meta", "库文件路径非法").with_detail(&r.path)
                })?;
            files.push(
                FileSpec::new(url, dest)
                    .sha1(r.sha1.as_deref())
                    .size(r.size),
            );
        }
    }
    if let Some(lc) = v.logging.as_ref().and_then(|l| l.client.as_ref())
        && let Some(id) = &lc.file.id
    {
        files.push(
            FileSpec::new(
                lc.file.url.clone(),
                paths.assets_dir().join("log_configs").join(id),
            )
            .sha1(lc.file.sha1.as_deref())
            .size(lc.file.size),
        );
    }
    if verify {
        for f in &mut files {
            f.verify_existing = true;
        }
    }
    Ok(files)
}

/// Download the asset index, then plan objects.
pub async fn plan_assets(
    ctx: &JobCtx,
    paths: &Paths,
    v: &VersionJson,
    verify: bool,
    local_roots: &[PathBuf],
) -> AppResult<(Vec<FileSpec>, Option<AssetIndex>)> {
    let Some(ai) = &v.asset_index else {
        return Ok((vec![], None));
    };
    let idx_path = paths
        .assets_dir()
        .join("indexes")
        .join(format!("{}.json", ai.id));
    let mut spec = FileSpec::new(ai.url.clone(), &idx_path)
        .sha1(ai.sha1.as_deref())
        .size(ai.size);
    spec.verify_existing = true;
    crate::reuse::fill(
        std::slice::from_ref(&spec),
        &paths.shared_dir(),
        local_roots,
    );
    ctx.download(vec![spec]).await?;
    let index: AssetIndex = serde_json::from_slice(&std::fs::read(&idx_path)?)?;
    let objects = paths.assets_dir().join("objects");
    let files = index
        .objects
        .values()
        .map(|o| {
            let rel = o.rel_path();
            let mut f = FileSpec::new(
                format!("{}/{}", mojang::RESOURCES_URL, rel),
                objects.join(&rel),
            )
            .sha1(Some(&o.hash))
            .size(Some(o.size));
            f.verify_existing = verify;
            f
        })
        .collect();
    Ok((files, Some(index)))
}

/// Copy assets into the legacy virtual layout (pre-1.7.3) when needed.
pub fn materialize_legacy_assets(
    paths: &Paths,
    index: &AssetIndex,
    game_dir: &Path,
    asset_id: &str,
) -> AppResult<()> {
    if !index.is_virtual && !index.map_to_resources {
        return Ok(());
    }
    let target = if index.map_to_resources {
        game_dir.join("resources")
    } else {
        paths.assets_dir().join("virtual").join(asset_id)
    };
    let objects = paths.assets_dir().join("objects");
    for (name, o) in &index.objects {
        let Some(dest) = crate::paths::safe_join(&target, name) else {
            continue;
        };
        if dest.exists() {
            continue;
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(objects.join(o.rel_path()), &dest)?;
    }
    Ok(())
}

/// Place the vanilla client jar at `versions/<id>/<id>.jar` for loader versions.
/// Loaders such as NeoForge identify the game jar by this file name.
pub fn link_version_jar(paths: &Paths, mc: &str, id: &str) -> AppResult<()> {
    if id == mc {
        return Ok(());
    }
    let src = paths.version_jar(mc);
    let dst = paths.version_jar(id);
    if dst.exists() && std::fs::metadata(&dst)?.len() == std::fs::metadata(&src)?.len() {
        return Ok(());
    }
    if let Some(p) = dst.parent() {
        std::fs::create_dir_all(p)?;
    }
    let _ = std::fs::remove_file(&dst);
    if std::fs::hard_link(&src, &dst).is_err() {
        std::fs::copy(&src, &dst)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Main install job
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallParams {
    pub instance_id: String,
    #[serde(default)]
    pub verify: bool,
    /// Another launcher's folders to reuse game files from (instance imports).
    #[serde(default)]
    pub local_roots: Vec<PathBuf>,
}

pub async fn install_instance(
    ctx: Arc<JobCtx>,
    state: Arc<AppState>,
    p: InstallParams,
) -> AppResult<()> {
    let inst = instance::get(&state.db, &p.instance_id)?;
    state.ensure_not_running(&inst.id)?;
    instance::set_install_state(&state.db, &inst.id, "installing", None)?;
    let r = install_inner(&ctx, &state, &inst, p.verify, &p.local_roots).await;
    match &r {
        Ok(version_id) => {
            instance::set_install_state(&state.db, &inst.id, "ready", Some(version_id))?
        }
        Err(e) => {
            let st = if e.is_cancelled() && inst.version_id.is_none() {
                "pending"
            } else if inst.version_id.is_some() {
                "ready"
            } else {
                "broken"
            };
            instance::set_install_state(&state.db, &inst.id, st, None)?;
        }
    }
    state.emit("instances://changed", &inst.id);
    r.map(|_| ())
}

async fn install_inner(
    ctx: &JobCtx,
    state: &AppState,
    inst: &Instance,
    verify: bool,
    local_roots: &[PathBuf],
) -> AppResult<String> {
    let paths = &state.paths;
    ctx.phase("获取版本信息");
    let vanilla = ensure_vanilla_json(ctx, state, &inst.mc_version, local_roots).await?;

    // Java first: Forge/NeoForge processors need it.
    ctx.phase("检查 Java");
    let req = java_requirement(&vanilla, inst);
    let eff = crate::settings::effective(&state.settings(), &inst.settings);
    let java = ensure_java(ctx, state, &req, eff.java_path.as_deref()).await?;

    // Loader version JSON
    let mut forge_prep = None;
    let version_id = match inst.loader.as_str() {
        "vanilla" => match &inst.optifine {
            Some(ed)
                if paths
                    .version_json(&crate::optifine::version_id(&inst.mc_version, ed))
                    .exists() =>
            {
                crate::optifine::version_id(&inst.mc_version, ed)
            }
            _ => inst.mc_version.clone(),
        },
        "fabric" => {
            let lv = inst.loader_version.as_deref().ctx("缺少 Fabric 版本")?;
            ctx.phase("获取 Fabric 版本信息");
            loaders::check_compat(
                &state.client(),
                &paths.meta_cache_dir(),
                "fabric",
                &inst.mc_version,
                lv,
            )
            .await?;
            let bytes = net::fetch_bytes(
                &state.client(),
                &loaders::fabric_profile_url(&inst.mc_version, lv),
            )
            .await?;
            let v: VersionJson = serde_json::from_slice(&bytes)?;
            if v.inherits_from.as_deref() != Some(inst.mc_version.as_str()) {
                return Err(AppError::new(
                    "invalid_meta",
                    "Fabric 返回的版本信息与所选 Minecraft 版本不一致",
                ));
            }
            write_json_atomic(&paths.version_json(&v.id), &bytes)?;
            v.id
        }
        "forge" | "neoforge" => {
            let lv = inst.loader_version.as_deref().ctx("缺少加载器版本")?;
            ctx.phase(format!(
                "获取 {} 安装器",
                loaders::loader_display(&inst.loader)
            ));
            loaders::check_compat(
                &state.client(),
                &paths.meta_cache_dir(),
                &inst.loader,
                &inst.mc_version,
                lv,
            )
            .await?;
            let prep = prepare_forge(ctx, state, &inst.loader, &inst.mc_version, lv).await?;
            let id = prep.version_id.clone();
            forge_prep = Some(prep);
            id
        }
        other => return Err(AppError::invalid(format!("不支持的加载器 {other}"))),
    };

    let merged = resolve_version(paths, &version_id)?;
    ctx.phase("准备下载文件");
    let mut files = plan_version_files(paths, &merged, &inst.mc_version, verify)?;
    if let Some(prep) = &forge_prep {
        files.extend(prep.extra_files.clone());
    }
    let (assets, index) = plan_assets(ctx, paths, &merged, verify, local_roots).await?;
    files.extend(assets);
    if !local_roots.is_empty() {
        ctx.phase("复用本地已有的游戏文件");
        files = reuse_local(files, state, local_roots).await?;
    }
    ctx.phase("下载游戏文件");
    ctx.download(files).await?;

    if let Some(prep) = &forge_prep {
        ctx.installing(format!("安装 {}", loaders::loader_display(&inst.loader)));
        run_forge_processors(ctx, state, prep, &java, &inst.mc_version, local_roots).await?;
    }
    ctx.installing("整理文件");
    link_version_jar(paths, &inst.mc_version, &version_id)?;
    if let (Some(index), Some(ai)) = (&index, &merged.asset_index) {
        materialize_legacy_assets(paths, index, &paths.game_dir(&inst.dir_name), &ai.id)?;
    }
    verify_libraries_present(paths, &merged)?;
    Ok(version_id)
}

/// Hard-link verified files from another launcher's folders into the shared store;
/// the download engine then skips every file that is now present.
async fn reuse_local(
    mut files: Vec<FileSpec>,
    state: &AppState,
    roots: &[PathBuf],
) -> AppResult<Vec<FileSpec>> {
    let shared = state.paths.shared_dir();
    // Some metadata (e.g. Fabric's loader/intermediary) lists no hash; a local copy
    // is only reused once the 40-byte .sha1 published next to the artifact confirms it.
    let client = state.client();
    for f in files
        .iter_mut()
        .filter(|f| f.hash.is_none() && crate::reuse::has_source(f, &shared, roots))
    {
        if let Some(url) = f.urls.last() {
            f.hash = fetch_sha1(&client, url)
                .await
                .map(crate::download::Hash::sha1);
        }
    }
    let roots = roots.to_vec();
    tokio::task::spawn_blocking(move || {
        let n = crate::reuse::fill(&files, &shared, &roots);
        tracing::info!(
            "reused {n} of {} game files from local launcher folders",
            files.len()
        );
        files
    })
    .await
    .map_err(|e| AppError::new("internal", "复用本地文件失败").with_detail(e))
}

fn missing_libraries(paths: &Paths, v: &VersionJson) -> Vec<String> {
    let env = Env::current();
    let mut missing = Vec::new();
    for lib in &v.libraries {
        for r in mojang::resolve_library(lib, &env) {
            if !paths.libraries_dir().join(&r.path).is_file() {
                missing.push(r.name.clone());
            }
        }
    }
    missing
}

/// After installation every classpath library must exist (including generated ones).
pub fn verify_libraries_present(paths: &Paths, v: &VersionJson) -> AppResult<()> {
    let mut missing = missing_libraries(paths, v);
    if !paths.version_jar(&v.id).is_file() {
        missing.push(format!("{}.jar", v.id));
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(AppError::new(
            "incomplete",
            format!("缺少 {} 个必需文件，请使用“修复”重新补全", missing.len()),
        )
        .with_detail(missing.join(", ")))
    }
}

// ---------------------------------------------------------------------------
// Forge / NeoForge installer
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
pub struct InstallProfile {
    #[serde(default)]
    pub spec: Option<u32>,
    #[serde(default)]
    pub json: Option<String>,
    #[serde(default)]
    pub minecraft: Option<String>,
    #[serde(default)]
    pub data: HashMap<String, SidedValue>,
    #[serde(default)]
    pub processors: Vec<Processor>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    /// Legacy (≤ 1.12.2 early builds) format
    #[serde(default)]
    pub install: Option<LegacyInstall>,
    #[serde(default, rename = "versionInfo")]
    pub version_info: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SidedValue {
    #[serde(default)]
    pub client: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Processor {
    pub jar: String,
    #[serde(default)]
    pub classpath: Vec<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub outputs: HashMap<String, String>,
    #[serde(default)]
    pub sides: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LegacyInstall {
    pub path: String,
    pub file_path: String,
}

#[derive(Debug, Clone)]
pub struct ForgePrep {
    pub installer: PathBuf,
    pub profile: InstallProfile,
    pub version_id: String,
    pub extra_files: Vec<FileSpec>,
}

async fn fetch_sha1(client: &reqwest::Client, url: &str) -> Option<String> {
    let b = net::fetch_bytes(client, &format!("{url}.sha1"))
        .await
        .ok()?;
    let s = String::from_utf8_lossy(&b)
        .split_whitespace()
        .next()?
        .to_lowercase();
    (s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit())).then_some(s)
}

pub async fn prepare_forge(
    ctx: &JobCtx,
    state: &AppState,
    loader: &str,
    mc: &str,
    lv: &str,
) -> AppResult<ForgePrep> {
    let paths = &state.paths;
    let url = if loader == "forge" {
        loaders::forge_installer_url(mc, lv)
    } else {
        loaders::neoforge_installer_url(mc, lv)
    };
    let file_name = url
        .rsplit('/')
        .next()
        .unwrap_or("installer.jar")
        .to_string();
    let installer = paths.cache_dir().join("installers").join(&file_name);
    let sha1 = fetch_sha1(&state.client(), &url).await;
    let mut spec = FileSpec::new(url.clone(), &installer).sha1(sha1.as_deref());
    spec.verify_existing = sha1.is_some();
    ctx.download(vec![spec]).await?;

    let inst_path = installer.clone();
    let profile_bytes = tokio::task::spawn_blocking(move || {
        archive::read_entry(&inst_path, "install_profile.json")
    })
    .await
    .map_err(|e| AppError::new("internal", "读取安装器失败").with_detail(e))??
    .ctx("安装器中缺少 install_profile.json，文件可能损坏")?;
    let profile: InstallProfile = serde_json::from_slice(&profile_bytes)?;

    // Legacy installer: versionInfo embedded, universal jar inside the installer root.
    if let (Some(vi), Some(li)) = (&profile.version_info, &profile.install) {
        let mut vj = vi.clone();
        let id = vj
            .get("id")
            .and_then(|x| x.as_str())
            .ctx("旧版安装器缺少版本 ID")?
            .to_string();
        if vj.get("inheritsFrom").is_none() {
            vj["inheritsFrom"] = serde_json::Value::String(mc.to_string());
        }
        // vanilla launcher uses "jar" to point at the parent jar; we link it instead
        if let Some(o) = vj.as_object_mut() {
            o.remove("jar");
        }
        write_json_atomic(&paths.version_json(&id), &serde_json::to_vec_pretty(&vj)?)?;
        let lib_path = mojang::maven_path(&li.path).ctx("旧版安装器的库坐标无效")?;
        let out = paths.libraries_dir().join(lib_path);
        archive::extract_entry(&installer, &li.file_path, &out)?;
        return Ok(ForgePrep {
            installer,
            profile,
            version_id: id,
            extra_files: vec![],
        });
    }

    let json_name = profile
        .json
        .clone()
        .unwrap_or_else(|| "/version.json".into());
    let vbytes = archive::read_entry(&installer, json_name.trim_start_matches('/'))?
        .ctx("安装器中缺少 version.json")?;
    let v: VersionJson = serde_json::from_slice(&vbytes)?;
    if let Some(pm) = &profile.minecraft
        && pm != mc
    {
        return Err(AppError::new(
            "incompatible",
            format!("安装器对应 Minecraft {pm}，与实例版本 {mc} 不一致"),
        ));
    }
    write_json_atomic(&paths.version_json(&v.id), &vbytes)?;

    // Libraries: processor deps + version libs. Artifacts with empty URLs are either
    // embedded in the installer under maven/ or produced by processors.
    let env = Env::current();
    let mut extra = Vec::new();
    let all_libs: Vec<&Library> = profile.libraries.iter().chain(v.libraries.iter()).collect();
    for lib in all_libs {
        for r in mojang::resolve_library(lib, &env) {
            let dest = paths.libraries_dir().join(&r.path);
            if r.url.is_empty() {
                let embedded = format!("maven/{}", r.path);
                if !dest.exists() {
                    archive::extract_entry(&installer, &embedded, &dest)?;
                }
                continue;
            }
            extra.push(
                FileSpec::new(r.url.clone(), dest)
                    .sha1(r.sha1.as_deref())
                    .size(r.size),
            );
        }
    }
    Ok(ForgePrep {
        installer,
        profile,
        version_id: v.id,
        extra_files: extra,
    })
}

fn manifest_main_class(jar: &Path) -> AppResult<String> {
    let mf = archive::read_entry(jar, "META-INF/MANIFEST.MF")?.ctx("处理器 jar 缺少 MANIFEST")?;
    let text = String::from_utf8_lossy(&mf);
    text.lines()
        .find_map(|l| l.strip_prefix("Main-Class:").map(|s| s.trim().to_string()))
        .ctx("处理器 jar 未声明 Main-Class")
}

pub async fn run_forge_processors(
    ctx: &JobCtx,
    state: &AppState,
    prep: &ForgePrep,
    java: &JavaInstall,
    mc: &str,
    local_roots: &[PathBuf],
) -> AppResult<()> {
    if prep.profile.processors.is_empty() {
        return Ok(());
    }
    let paths = &state.paths;
    let libs = paths.libraries_dir();
    let work = paths
        .tmp_dir()
        .join(format!("forge-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&work)?;
    let result = async {
        let mut vars: HashMap<String, String> = HashMap::new();
        vars.insert("SIDE".into(), "client".into());
        vars.insert(
            "MINECRAFT_JAR".into(),
            paths.version_jar(mc).to_string_lossy().into(),
        );
        vars.insert("MINECRAFT_VERSION".into(), mc.into());
        vars.insert("ROOT".into(), work.to_string_lossy().into());
        vars.insert("INSTALLER".into(), prep.installer.to_string_lossy().into());
        vars.insert("LIBRARY_DIR".into(), libs.to_string_lossy().into());
        for (k, v) in &prep.profile.data {
            let val = data_value(&v.client, &libs, &prep.installer, &work)?;
            vars.insert(k.clone(), val);
        }
        let procs: Vec<&Processor> = prep
            .profile
            .processors
            .iter()
            .filter(|p| {
                p.sides
                    .as_ref()
                    .map(|s| s.iter().any(|x| x == "client"))
                    .unwrap_or(true)
            })
            .collect();
        let outputs: Vec<Vec<(PathBuf, String)>> = procs
            .iter()
            .map(|p| {
                p.outputs
                    .iter()
                    .map(|(k, v)| {
                        Ok((
                            PathBuf::from(expand(k, &vars, &libs)?),
                            expand(v, &vars, &libs)?.trim_matches('\'').to_lowercase(),
                        ))
                    })
                    .collect::<AppResult<_>>()
            })
            .collect::<AppResult<_>>()?;
        let done = |outs: &[(PathBuf, String)]| {
            !outs.is_empty()
                && outs.iter().all(|(f, sha)| {
                    f.is_file()
                        && crate::download::sha1_file(f)
                            .map(|h| &h == sha)
                            .unwrap_or(false)
                })
        };
        if !local_roots.is_empty() {
            // Outputs another launcher already generated (same hashes) need no rerun.
            let reusable: Vec<FileSpec> = outputs
                .iter()
                .flatten()
                .map(|(f, sha)| crate::reuse::sha1_spec(f.clone(), sha))
                .collect();
            crate::reuse::fill(&reusable, &paths.shared_dir(), local_roots);
            // When every hashed output is in place and the loader's libraries all exist,
            // the steps without declared outputs (e.g. downloading Mojang mappings) would
            // only produce intermediates for those outputs: skip the whole chain.
            let finished = outputs.iter().any(|o| !o.is_empty())
                && outputs.iter().all(|o| o.is_empty() || done(o))
                && resolve_version(paths, &prep.version_id)
                    .is_ok_and(|v| missing_libraries(paths, &v).is_empty());
            if finished {
                return Ok(());
            }
        }
        for (i, p) in procs.iter().enumerate() {
            ctx.check()?;
            ctx.installing(format!("运行安装处理器 {}/{}", i + 1, procs.len()));
            let outputs = &outputs[i];
            if done(outputs) {
                continue; // already done (e.g. repair run)
            }
            let jar = libs.join(mojang::maven_path(&p.jar).ctx("处理器坐标无效")?);
            let main = manifest_main_class(&jar)?;
            let mut cp = vec![jar.clone()];
            for c in &p.classpath {
                cp.push(libs.join(mojang::maven_path(c).ctx("处理器依赖坐标无效")?));
            }
            let sep = if cfg!(windows) { ";" } else { ":" };
            let cp_s = cp
                .iter()
                .map(|x| x.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(sep);
            let mut args = vec!["-cp".to_string(), cp_s, main];
            for a in &p.args {
                args.push(expand(a, &vars, &libs)?);
            }
            run_java(ctx, &java.path, &args, &work).await?;
            for (f, sha) in outputs {
                let got = crate::download::sha1_file(f).map_err(|_| {
                    AppError::new("installer", "安装处理器未生成预期文件").with_detail(f.display())
                })?;
                if &got != sha {
                    let _ = std::fs::remove_file(f);
                    return Err(
                        AppError::new("hash_mismatch", "安装处理器生成的文件校验失败")
                            .with_detail(f.display()),
                    );
                }
            }
        }
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&work);
    result
}

fn data_value(v: &str, libs: &Path, installer: &Path, work: &Path) -> AppResult<String> {
    if v.starts_with('[') && v.ends_with(']') {
        let p = mojang::maven_path(&v[1..v.len() - 1]).ctx("安装数据中的库坐标无效")?;
        return Ok(libs.join(p).to_string_lossy().into());
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return Ok(v[1..v.len() - 1].to_string());
    }
    if let Some(rel) = v.strip_prefix('/') {
        let out = crate::paths::safe_join(work, rel).ctx("安装数据路径非法")?;
        archive::extract_entry(installer, rel, &out)?;
        return Ok(out.to_string_lossy().into());
    }
    Ok(v.to_string())
}

fn expand(a: &str, vars: &HashMap<String, String>, libs: &Path) -> AppResult<String> {
    if a.starts_with('[') && a.ends_with(']') {
        let p = mojang::maven_path(&a[1..a.len() - 1]).ctx("处理器参数中的库坐标无效")?;
        return Ok(libs.join(p).to_string_lossy().into());
    }
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"\{([A-Z_]+)\}").expect("regex"));
    let mut missing = None;
    let out = re
        .replace_all(a, |c: &regex::Captures| match vars.get(&c[1]) {
            Some(v) => v.clone(),
            None => {
                missing = Some(c[1].to_string());
                c[0].to_string()
            }
        })
        .into_owned();
    if let Some(m) = missing {
        return Err(AppError::new("installer", "安装处理器参数缺少数据").with_detail(m));
    }
    Ok(out)
}

/// Run a Java helper process (installer processors) with cancellation and a timeout.
pub async fn run_java(ctx: &JobCtx, java: &str, args: &[String], cwd: &Path) -> AppResult<()> {
    let mut cmd = tokio::process::Command::new(java);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let child = cmd
        .spawn()
        .map_err(|e| AppError::new("java", "无法启动 Java").with_detail(e))?;
    let ctl = ctx.control();
    let out = tokio::select! {
        o = child.wait_with_output() => o?,
        _ = ctl.cancel.cancelled() => return Err(AppError::cancelled()),
        _ = tokio::time::sleep(Duration::from_secs(15 * 60)) => return Err(AppError::new("timeout", "安装处理器运行超时")),
    };
    if !out.status.success() {
        let mut text = String::from_utf8_lossy(&out.stdout).to_string();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let tail: String = text
            .lines()
            .rev()
            .take(30)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        return Err(AppError::new(
            "installer",
            format!("安装处理器运行失败（退出码 {:?}）", out.status.code()),
        )
        .with_detail(tail));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_processor_args() {
        let mut vars = HashMap::new();
        vars.insert("SIDE".to_string(), "client".to_string());
        vars.insert("ROOT".to_string(), "/w".to_string());
        let libs = Path::new("/libs");
        assert_eq!(expand("{SIDE}", &vars, libs).unwrap(), "client");
        assert_eq!(
            expand("{ROOT}/libraries/", &vars, libs).unwrap(),
            "/w/libraries/"
        );
        assert_eq!(expand("--flag", &vars, libs).unwrap(), "--flag");
        assert_eq!(
            PathBuf::from(
                expand("[net.minecraft:client:1.21.1:mappings@tsrg]", &vars, libs).unwrap()
            ),
            libs.join("net/minecraft/client/1.21.1/client-1.21.1-mappings.tsrg")
        );
        assert!(expand("{NOPE}", &vars, libs).is_err());
    }

    #[test]
    fn data_values() {
        let libs = Path::new("/libs");
        assert_eq!(
            data_value("'abc'", libs, Path::new("x"), Path::new("w")).unwrap(),
            "abc"
        );
        assert_eq!(
            PathBuf::from(data_value("[a.b:c:1]", libs, Path::new("x"), Path::new("w")).unwrap()),
            libs.join("a/b/c/1/c-1.jar")
        );
    }

    #[test]
    fn install_profile_parses_both_formats() {
        let modern: InstallProfile = serde_json::from_str(
            r#"{"spec":1,"json":"/version.json","minecraft":"1.21.1","data":{"BINPATCH":{"client":"/data/client.lzma","server":"/data/server.lzma"}},
            "processors":[{"sides":["server"],"jar":"a:b:1","args":[]},{"jar":"c:d:2","classpath":["e:f:3"],"args":["--x","{BINPATCH}"],"outputs":{"{P}":"{P_SHA}"}}],"libraries":[]}"#,
        )
        .unwrap();
        assert_eq!(modern.processors.len(), 2);
        assert_eq!(modern.data["BINPATCH"].client, "/data/client.lzma");
        let legacy: InstallProfile = serde_json::from_str(
            r#"{"install":{"path":"net.minecraftforge:forge:1.7.10-10.13.4.1614-1.7.10","filePath":"forge-universal.jar","minecraft":"1.7.10"},"versionInfo":{"id":"1.7.10-Forge","libraries":[]}}"#,
        )
        .unwrap();
        assert!(legacy.version_info.is_some());
        assert_eq!(legacy.install.unwrap().file_path, "forge-universal.jar");
    }

    #[test]
    fn components() {
        assert_eq!(component_for_major(8), "jre-legacy");
        assert_eq!(component_for_major(17), "java-runtime-gamma");
        assert_eq!(component_for_major(21), "java-runtime-delta");
        assert_eq!(component_for_major(25), "java-runtime-epsilon");
    }
}
