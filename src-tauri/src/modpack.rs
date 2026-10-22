//! Modpacks: Modrinth `.mrpack` import/export and CurseForge modpack import.
//!
//! mrpack spec: https://support.modrinth.com/en/articles/8802351-modrinth-modpack-format-mrpack
//! — file paths are validated against the game dir, download hosts are limited to
//! the hosts the spec allows, and every file is hash-verified.
//! CurseForge packs need an API key to resolve file IDs; files whose authors
//! disabled third-party downloads are listed for manual download instead.

use crate::archive;
use crate::content::{curseforge, local, modrinth};
use crate::download::{FileSpec, Hash};
use crate::error::{AppError, AppResult, Context};
use crate::install;
use crate::instance::{self, Instance, NewInstance};
use crate::jobs::JobCtx;
use crate::paths::safe_join;
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const MRPACK_HOSTS: &[&str] = &[
    "cdn.modrinth.com",
    "github.com",
    "raw.githubusercontent.com",
    "gitlab.com",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrIndex {
    pub format_version: u32,
    pub game: String,
    pub version_id: String,
    pub name: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub files: Vec<MrFile>,
    pub dependencies: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MrFile {
    pub path: String,
    pub hashes: HashMap<String, String>,
    #[serde(default)]
    pub env: Option<HashMap<String, String>>,
    pub downloads: Vec<String>,
    pub file_size: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackSummary {
    /// `mrpack` | `curseforge`
    pub format: String,
    pub name: String,
    pub version: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub file_count: usize,
    pub skipped_server_only: usize,
    pub has_overrides: bool,
    pub warnings: Vec<String>,
}

pub fn mr_loader(deps: &HashMap<String, String>) -> AppResult<(String, Option<String>)> {
    for (k, l) in [
        ("fabric-loader", "fabric"),
        ("forge", "forge"),
        ("neoforge", "neoforge"),
    ] {
        if let Some(v) = deps.get(k) {
            return Ok((l.into(), Some(v.clone())));
        }
    }
    if deps.contains_key("quilt-loader") {
        return Err(AppError::new(
            "unsupported_loader",
            "该整合包使用 Quilt 加载器，CubeLaunch 目前不支持 Quilt",
        ));
    }
    Ok(("vanilla".into(), None))
}

pub fn validate_mr_file(f: &MrFile) -> AppResult<()> {
    let p = f.path.replace('\\', "/");
    if safe_join(Path::new("/x"), &p).is_none() {
        return Err(
            AppError::new("unsafe_archive", "整合包包含非法的文件路径").with_detail(&f.path)
        );
    }
    if f.file_size > 2 * 1024 * 1024 * 1024 {
        return Err(AppError::new("invalid_meta", "整合包声明的文件大小异常").with_detail(&f.path));
    }
    if !f.hashes.contains_key("sha1") && !f.hashes.contains_key("sha512") {
        return Err(
            AppError::new("invalid_meta", "整合包文件缺少哈希，无法校验").with_detail(&f.path),
        );
    }
    if f.downloads.is_empty() {
        return Err(AppError::new("invalid_meta", "整合包文件缺少下载地址").with_detail(&f.path));
    }
    for d in &f.downloads {
        let u = url::Url::parse(d)
            .map_err(|_| AppError::new("invalid_meta", "整合包下载地址无效").with_detail(d))?;
        if u.scheme() != "https" || !MRPACK_HOSTS.contains(&u.host_str().unwrap_or("")) {
            return Err(
                AppError::new("untrusted_host", "整合包包含不在允许列表中的下载地址")
                    .with_detail(d),
            );
        }
    }
    Ok(())
}

fn read_mr_index(pack: &Path) -> AppResult<MrIndex> {
    let b = archive::read_entry(pack, "modrinth.index.json")?
        .ctx("不是有效的 .mrpack 文件（缺少 modrinth.index.json）")?;
    let idx: MrIndex = serde_json::from_slice(&b)?;
    if idx.game != "minecraft" {
        return Err(AppError::invalid("整合包不是 Minecraft 整合包"));
    }
    Ok(idx)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfManifest {
    minecraft: CfMinecraft,
    #[serde(default)]
    name: String,
    #[serde(default)]
    version: String,
    files: Vec<CfFile>,
    #[serde(default)]
    overrides: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfMinecraft {
    version: String,
    #[serde(default)]
    mod_loaders: Vec<CfLoader>,
}

#[derive(Debug, Clone, Deserialize)]
struct CfLoader {
    id: String,
    #[serde(default)]
    primary: bool,
}

#[derive(Debug, Clone, Deserialize)]
struct CfFile {
    #[serde(rename = "projectID")]
    project_id: u64,
    #[serde(rename = "fileID")]
    file_id: u64,
    #[serde(default = "yes")]
    required: bool,
}

fn yes() -> bool {
    true
}

fn cf_loader(m: &CfMinecraft) -> AppResult<(String, Option<String>)> {
    let l = m
        .mod_loaders
        .iter()
        .find(|l| l.primary)
        .or_else(|| m.mod_loaders.first());
    let Some(l) = l else {
        return Ok(("vanilla".into(), None));
    };
    let (name, ver) = l.id.split_once('-').ctx("无法识别整合包的加载器")?;
    let ver = ver.strip_prefix(&format!("{}-", m.version)).unwrap_or(ver);
    match name {
        "forge" | "fabric" | "neoforge" => Ok((name.into(), Some(ver.into()))),
        other => Err(AppError::new(
            "unsupported_loader",
            format!("不支持的整合包加载器：{other}"),
        )),
    }
}

pub fn inspect(pack: &Path) -> AppResult<PackSummary> {
    if archive::read_entry(pack, "modrinth.index.json")?.is_some() {
        let idx = read_mr_index(pack)?;
        let (loader, lv) = mr_loader(&idx.dependencies)?;
        let mut warnings = Vec::new();
        let mut skipped = 0;
        for f in &idx.files {
            validate_mr_file(f)?;
            if f.env
                .as_ref()
                .and_then(|e| e.get("client"))
                .map(|c| c == "unsupported")
                .unwrap_or(false)
            {
                skipped += 1;
            }
        }
        if skipped > 0 {
            warnings.push(format!("{skipped} 个仅服务端文件不会安装到客户端"));
        }
        let entries = archive::list_entries(pack)?;
        return Ok(PackSummary {
            format: "mrpack".into(),
            name: idx.name.clone(),
            version: idx.version_id.clone(),
            mc_version: idx
                .dependencies
                .get("minecraft")
                .cloned()
                .ctx("整合包未声明 Minecraft 版本")?,
            loader,
            loader_version: lv,
            file_count: idx.files.len() - skipped,
            skipped_server_only: skipped,
            has_overrides: entries
                .iter()
                .any(|e| e.starts_with("overrides/") || e.starts_with("client-overrides/")),
            warnings,
        });
    }
    if let Some(b) = archive::read_entry(pack, "manifest.json")? {
        let m: CfManifest = serde_json::from_slice(&b).map_err(|e| {
            AppError::invalid("manifest.json 不是 CurseForge 整合包格式").with_detail(e)
        })?;
        let (loader, lv) = cf_loader(&m.minecraft)?;
        let mut warnings = Vec::new();
        if !curseforge::is_configured() {
            warnings.push("未配置 CurseForge API Key：无法自动下载整合包中的模组，只能导入 overrides 中的文件".into());
        }
        return Ok(PackSummary {
            format: "curseforge".into(),
            name: m.name.clone(),
            version: m.version.clone(),
            mc_version: m.minecraft.version.clone(),
            loader,
            loader_version: lv,
            file_count: m.files.iter().filter(|f| f.required).count(),
            skipped_server_only: 0,
            has_overrides: true,
            warnings,
        });
    }
    Err(AppError::invalid(
        "无法识别的整合包格式（支持 .mrpack 与 CurseForge .zip）",
    ))
}

/// Create the instance and queue the import job. The pack is copied into the
/// cache so a resumed job does not depend on the original file location.
pub fn start_import(
    state: &Arc<AppState>,
    pack: &Path,
    name: Option<String>,
) -> AppResult<Instance> {
    let s = inspect(pack)?;
    let inst = instance::create(
        &state.db,
        &state.paths,
        &NewInstance {
            name: name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| {
                if s.version.is_empty() {
                    s.name.clone()
                } else {
                    format!("{} {}", s.name, s.version)
                }
            }),
            mc_version: s.mc_version.clone(),
            loader: s.loader.clone(),
            loader_version: s.loader_version.clone(),
            group: Some("整合包".into()),
            icon: None,
        },
    )?;
    let dir = state.paths.cache_dir().join("imports");
    std::fs::create_dir_all(&dir)?;
    let copy = dir.join(format!("{}.pack", inst.id));
    std::fs::copy(pack, &copy)?;
    state.jobs.submit(
        "import_modpack",
        &format!("导入整合包 {}", inst.name),
        Some(&inst.id),
        serde_json::json!({"instanceId": inst.id, "pack": copy.to_string_lossy(), "format": s.format}),
    )?;
    Ok(inst)
}

/// Install a modpack straight from a Modrinth version (Discover page).
pub async fn start_import_modrinth(
    state: &Arc<AppState>,
    version_id: &str,
    name: Option<String>,
) -> AppResult<Instance> {
    let v = crate::content::ContentSource::version(
        &modrinth::Modrinth::new(state.client()),
        version_id,
    )
    .await?;
    let f = v.primary_file().ctx("该整合包版本没有文件")?.clone();
    let url = f.url.clone().ctx("该整合包没有下载地址")?;
    let tmp = state
        .paths
        .tmp_dir()
        .join(format!("{}.mrpack", uuid::Uuid::new_v4().simple()));
    let (ctl, _tx) = crate::download::Control::standalone();
    let mut spec = FileSpec::new(url, &tmp).size(Some(f.size));
    spec.hash = f
        .sha512
        .clone()
        .map(Hash::Sha512)
        .or_else(|| f.sha1.clone().map(Hash::sha1));
    state
        .engine
        .download_one(&spec, &Arc::new(Default::default()), &ctl)
        .await?;
    let r = start_import(state, &tmp, name);
    let _ = std::fs::remove_file(&tmp);
    r
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualFile {
    pub title: String,
    pub file_name: String,
    pub folder: String,
    pub page_url: String,
}

pub async fn run_import_job(
    ctx: Arc<JobCtx>,
    state: Arc<AppState>,
    params: serde_json::Value,
) -> AppResult<()> {
    let iid = params["instanceId"].as_str().ctx("缺少实例")?.to_string();
    let pack = PathBuf::from(params["pack"].as_str().ctx("缺少整合包路径")?);
    let format = params["format"].as_str().unwrap_or("mrpack").to_string();
    let inst = instance::get(&state.db, &iid)?;
    if !pack.exists() {
        return Err(AppError::not_found("整合包缓存文件已不存在，请重新导入"));
    }
    let game = state.paths.game_dir(&inst.dir_name);
    instance::set_install_state(&state.db, &iid, "installing", None)?;
    let r = async {
        if format == "mrpack" {
            import_mrpack_files(&ctx, &state, &inst, &pack, &game).await?;
        } else {
            import_cf_files(&ctx, &state, &inst, &pack, &game).await?;
        }
        Ok::<_, AppError>(())
    }
    .await;
    if let Err(e) = r {
        instance::set_install_state(&state.db, &iid, "broken", None)?;
        return Err(e);
    }
    install::install_instance(
        ctx,
        state.clone(),
        install::InstallParams {
            instance_id: iid,
            verify: false,
            local_roots: vec![],
        },
    )
    .await?;
    let _ = std::fs::remove_file(&pack);
    Ok(())
}

async fn import_mrpack_files(
    ctx: &JobCtx,
    state: &AppState,
    inst: &Instance,
    pack: &Path,
    game: &Path,
) -> AppResult<()> {
    let idx = read_mr_index(pack)?;
    let mut files = Vec::new();
    let mut recs: Vec<(String, MrFile)> = Vec::new();
    for f in &idx.files {
        validate_mr_file(f)?;
        if f.env
            .as_ref()
            .and_then(|e| e.get("client"))
            .map(|c| c == "unsupported")
            .unwrap_or(false)
        {
            continue;
        }
        let dest = safe_join(game, &f.path).ctx("非法路径")?;
        let mut urls: Vec<String> = Vec::new();
        for d in &f.downloads {
            for u in crate::net::candidate_urls(d) {
                if !urls.contains(&u) {
                    urls.push(u);
                }
            }
        }
        let mut spec = FileSpec {
            urls,
            dest,
            size: Some(f.file_size),
            hash: None,
            verify_existing: true,
        };
        spec.hash = f
            .hashes
            .get("sha512")
            .map(|h| Hash::Sha512(h.clone()))
            .or_else(|| f.hashes.get("sha1").map(|h| Hash::sha1(h.clone())));
        files.push(spec);
        recs.push((f.path.replace('\\', "/"), f.clone()));
    }
    ctx.phase("下载整合包文件");
    ctx.download(files).await?;
    ctx.installing("解压覆盖文件");
    let pack2 = pack.to_path_buf();
    let game2 = game.to_path_buf();
    tokio::task::spawn_blocking(move || -> AppResult<()> {
        archive::extract(&pack2, &game2, Some("overrides/"), &[])?;
        archive::extract(&pack2, &game2, Some("client-overrides/"), &[])?;
        Ok(())
    })
    .await
    .map_err(|e| AppError::new("internal", "解压失败").with_detail(e))??;
    // Identify downloaded files on Modrinth by hash so updates work later.
    let sha1s: Vec<String> = recs
        .iter()
        .filter_map(|(_, f)| f.hashes.get("sha1").cloned())
        .collect();
    let found = modrinth::Modrinth::new(state.client())
        .versions_by_hash(&sha1s)
        .await
        .unwrap_or_default();
    let titles = project_titles(
        state,
        found.values().map(|v| v.project_id.clone()).collect(),
    )
    .await;
    for kind in ["mod", "resourcepack", "shader"] {
        for r in local::scan(&state.db, &state.paths, inst, kind)? {
            let Some(sha1) = &r.sha1 else { continue };
            if let Some(v) = found.get(sha1) {
                let mut n = r.clone();
                n.source = "modrinth".into();
                n.project_id = Some(v.project_id.clone());
                n.version_id = Some(v.id.clone());
                n.version_number = Some(v.version_number.clone());
                n.title = titles.get(&v.project_id).cloned();
                n.sha512 = v
                    .files
                    .iter()
                    .find(|f| f.sha1.as_deref() == Some(sha1))
                    .and_then(|f| f.sha512.clone());
                local::insert(&state.db, &n)?;
            }
        }
    }
    Ok(())
}

async fn project_titles(state: &AppState, ids: Vec<String>) -> HashMap<String, String> {
    let m = modrinth::Modrinth::new(state.client());
    let mut out = HashMap::new();
    for chunk in ids.chunks(100) {
        if let Ok(ps) = crate::content::ContentSource::projects(&m, chunk).await {
            for p in ps {
                out.insert(p.id, p.title);
            }
        }
    }
    out
}

async fn import_cf_files(
    ctx: &JobCtx,
    state: &AppState,
    inst: &Instance,
    pack: &Path,
    game: &Path,
) -> AppResult<()> {
    let b = archive::read_entry(pack, "manifest.json")?.ctx("缺少 manifest.json")?;
    let m: CfManifest = serde_json::from_slice(&b)?;
    let overrides = m.overrides.clone().unwrap_or_else(|| "overrides".into());
    let mut manual: Vec<ManualFile> = Vec::new();
    match curseforge::api_key() {
        Ok(key) => {
            let cf = curseforge::CurseForge::new(state.client(), key)?;
            let req: Vec<&CfFile> = m.files.iter().filter(|f| f.required).collect();
            let ids: Vec<u64> = req.iter().map(|f| f.file_id).collect();
            ctx.phase("解析 CurseForge 文件");
            let mut versions = Vec::new();
            for chunk in ids.chunks(500) {
                versions.extend(cf.files(chunk).await?);
            }
            let pids: Vec<u64> = req.iter().map(|f| f.project_id).collect();
            let mut projects = Vec::new();
            for chunk in pids.chunks(500) {
                projects.extend(cf.mods(chunk).await?);
            }
            let mut specs = Vec::new();
            let mut rows = Vec::new();
            for v in &versions {
                let p = projects.iter().find(|p| p.id == v.project_id);
                let kind = p.map(|p| p.kind.clone()).unwrap_or_else(|| "mod".into());
                let folder = crate::content::folder_for(&kind).unwrap_or("mods");
                let Some(f) = v.primary_file() else { continue };
                let name = f.file_name.clone();
                if name.contains('/') || name.contains('\\') || name.contains("..") {
                    return Err(
                        AppError::new("invalid_meta", "整合包文件名不安全").with_detail(name)
                    );
                }
                match &f.url {
                    Some(u) if crate::net::is_safe_download_url(u) => {
                        let mut s = FileSpec::new(u.clone(), game.join(folder).join(&name))
                            .size(Some(f.size));
                        s.hash = f.sha1.clone().map(Hash::sha1);
                        specs.push(s);
                        rows.push((
                            kind,
                            v.clone(),
                            p.map(|p| p.title.clone()).unwrap_or_default(),
                        ));
                    }
                    _ => manual.push(ManualFile {
                        title: p
                            .map(|p| p.title.clone())
                            .unwrap_or_else(|| v.project_id.clone()),
                        file_name: name,
                        folder: folder.into(),
                        page_url: p
                            .map(|p| {
                                format!(
                                    "https://www.curseforge.com/minecraft/mc-mods/{}/files/{}",
                                    p.slug, v.id
                                )
                            })
                            .unwrap_or_default(),
                    }),
                }
            }
            ctx.phase("下载整合包文件");
            ctx.download(specs).await?;
            for (kind, v, title) in rows {
                let f = v.primary_file().cloned().ctx("缺少文件")?;
                local::insert(
                    &state.db,
                    &local::Installed {
                        id: 0,
                        instance_id: inst.id.clone(),
                        kind,
                        file_name: f.file_name,
                        enabled: true,
                        source: "curseforge".into(),
                        project_id: Some(v.project_id.clone()),
                        version_id: Some(v.id.clone()),
                        version_number: Some(v.version_number.clone()),
                        title: Some(title),
                        sha1: f.sha1,
                        sha512: None,
                        size: Some(f.size as i64),
                        client_side: None,
                        dependency_of: None,
                        installed_at: crate::db::now(),
                        is_dir: false,
                    },
                )?;
            }
        }
        Err(_) => {
            for f in m.files.iter().filter(|f| f.required) {
                manual.push(ManualFile {
                    title: format!("项目 {}", f.project_id),
                    file_name: format!("文件 {}", f.file_id),
                    folder: "mods".into(),
                    page_url: format!("https://www.curseforge.com/projects/{}", f.project_id),
                });
            }
        }
    }
    ctx.installing("解压覆盖文件");
    archive::extract(
        pack,
        game,
        Some(&format!("{}/", overrides.trim_end_matches('/'))),
        &[],
    )?;
    let manual_path = state
        .paths
        .instance_dir(&inst.dir_name)
        .join("import-manual.json");
    if manual.is_empty() {
        let _ = std::fs::remove_file(&manual_path);
    } else {
        std::fs::write(&manual_path, serde_json::to_vec_pretty(&manual)?)?;
    }
    Ok(())
}

pub fn manual_files(state: &AppState, inst: &Instance) -> Vec<ManualFile> {
    std::fs::read(
        state
            .paths
            .instance_dir(&inst.dir_name)
            .join("import-manual.json"),
    )
    .ok()
    .and_then(|b| serde_json::from_slice(&b).ok())
    .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOptions {
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub summary: Option<String>,
    /// Top-level folders/files of the game dir to include as overrides.
    pub include: Vec<String>,
}

/// Export an instance as `.mrpack`. Modrinth-identified files are referenced by
/// URL + hashes; everything else that is selected goes into `overrides/`.
pub async fn export_mrpack(
    state: &AppState,
    inst: &Instance,
    dest: &Path,
    o: &ExportOptions,
) -> AppResult<usize> {
    use std::io::Write;
    let game = state.paths.game_dir(&inst.dir_name);
    let recs: Vec<local::Installed> = ["mod", "resourcepack", "shader"]
        .iter()
        .flat_map(|k| local::scan(&state.db, &state.paths, inst, k).unwrap_or_default())
        .filter(|r| r.enabled)
        .collect();
    let mr_ids: Vec<String> = recs
        .iter()
        .filter(|r| r.source == "modrinth")
        .filter_map(|r| r.version_id.clone())
        .collect();
    let versions = modrinth::Modrinth::new(state.client())
        .versions_by_ids(&mr_ids)
        .await?;
    let mut files = Vec::new();
    let mut referenced: Vec<String> = Vec::new();
    for r in &recs {
        let Some(v) = versions
            .iter()
            .find(|v| Some(&v.id) == r.version_id.as_ref())
        else {
            continue;
        };
        let Some(f) = v
            .files
            .iter()
            .find(|f| f.file_name == r.file_name || (f.sha1.is_some() && f.sha1 == r.sha1))
        else {
            continue;
        };
        let (Some(url), Some(sha1), Some(sha512)) = (&f.url, &f.sha1, &f.sha512) else {
            continue;
        };
        let folder = crate::content::folder_for(&r.kind)?;
        let path = format!("{folder}/{}", r.file_name);
        files.push(MrFile {
            path: path.clone(),
            hashes: HashMap::from([
                ("sha1".to_string(), sha1.clone()),
                ("sha512".to_string(), sha512.clone()),
            ]),
            env: Some(HashMap::from([
                ("client".into(), "required".into()),
                (
                    "server".into(),
                    if r.client_side.as_deref() == Some("required") {
                        "unsupported".into()
                    } else {
                        "optional".into()
                    },
                ),
            ])),
            downloads: vec![url.clone()],
            file_size: f.size,
        });
        referenced.push(path);
    }
    let mut deps = HashMap::from([("minecraft".to_string(), inst.mc_version.clone())]);
    match (inst.loader.as_str(), &inst.loader_version) {
        ("fabric", Some(v)) => deps.insert("fabric-loader".into(), v.clone()),
        ("forge", Some(v)) => deps.insert("forge".into(), v.clone()),
        ("neoforge", Some(v)) => deps.insert("neoforge".into(), v.clone()),
        _ => None,
    };
    let index = MrIndex {
        format_version: 1,
        game: "minecraft".into(),
        version_id: o.version.clone(),
        name: o.name.clone(),
        summary: o.summary.clone(),
        files,
        dependencies: deps,
    };
    let tmp = crate::download::part_path(dest);
    let mut w = zip::ZipWriter::new(std::fs::File::create(&tmp)?);
    w.start_file(
        "modrinth.index.json",
        zip::write::SimpleFileOptions::default(),
    )?;
    w.write_all(&serde_json::to_vec_pretty(&index)?)?;
    let include = o.include.clone();
    let referenced2 = referenced.clone();
    archive::add_dir(&mut w, &game, "overrides", &|rel: &str| {
        let top = rel.split('/').next().unwrap_or("");
        include.iter().any(|i| i == top)
            && !referenced2.iter().any(|r| r == rel)
            && !rel.ends_with(".disabled")
    })?;
    w.finish()?;
    std::fs::rename(&tmp, dest)?;
    Ok(index.files.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn mrf(path: &str, url: &str) -> MrFile {
        MrFile {
            path: path.into(),
            hashes: HashMap::from([("sha1".into(), "a".into())]),
            env: None,
            downloads: vec![url.into()],
            file_size: 1,
        }
    }

    #[test]
    fn mrpack_file_validation() {
        assert!(
            validate_mr_file(&mrf("mods/a.jar", "https://cdn.modrinth.com/data/x/a.jar")).is_ok()
        );
        assert_eq!(
            validate_mr_file(&mrf("../../evil.jar", "https://cdn.modrinth.com/a"))
                .unwrap_err()
                .code,
            "unsafe_archive"
        );
        assert_eq!(
            validate_mr_file(&mrf("mods/a.jar", "https://evil.example.com/a.jar"))
                .unwrap_err()
                .code,
            "untrusted_host"
        );
        assert!(validate_mr_file(&mrf("mods/a.jar", "http://cdn.modrinth.com/a.jar")).is_err());
        let mut f = mrf("mods/a.jar", "https://github.com/a");
        f.hashes.clear();
        assert!(validate_mr_file(&f).is_err());
    }

    #[test]
    fn loaders_from_dependencies() {
        let d = HashMap::from([
            ("minecraft".to_string(), "1.21.1".to_string()),
            ("fabric-loader".to_string(), "0.16.0".to_string()),
        ]);
        assert_eq!(
            mr_loader(&d).unwrap(),
            ("fabric".into(), Some("0.16.0".into()))
        );
        let q = HashMap::from([("quilt-loader".to_string(), "0.1".to_string())]);
        assert!(mr_loader(&q).is_err());
        let cf = CfMinecraft {
            version: "1.20.1".into(),
            mod_loaders: vec![CfLoader {
                id: "forge-47.2.0".into(),
                primary: true,
            }],
        };
        assert_eq!(
            cf_loader(&cf).unwrap(),
            ("forge".into(), Some("47.2.0".into()))
        );
        let cf = CfMinecraft {
            version: "1.20.1".into(),
            mod_loaders: vec![CfLoader {
                id: "neoforge-1.20.1-47.1.106".into(),
                primary: true,
            }],
        };
        assert_eq!(cf_loader(&cf).unwrap().1.as_deref(), Some("47.1.106"));
    }

    #[test]
    fn inspect_mrpack() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("p.mrpack");
        let mut w = zip::ZipWriter::new(std::fs::File::create(&p).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        w.start_file("modrinth.index.json", o).unwrap();
        w.write_all(br#"{"formatVersion":1,"game":"minecraft","versionId":"1.0","name":"Pack","files":[
            {"path":"mods/a.jar","hashes":{"sha1":"a","sha512":"b"},"env":{"client":"required","server":"required"},"downloads":["https://cdn.modrinth.com/a.jar"],"fileSize":3},
            {"path":"mods/s.jar","hashes":{"sha1":"c"},"env":{"client":"unsupported","server":"required"},"downloads":["https://cdn.modrinth.com/s.jar"],"fileSize":3}],
            "dependencies":{"minecraft":"1.21.1","fabric-loader":"0.17.2"}}"#).unwrap();
        w.start_file("overrides/config/x.toml", o).unwrap();
        w.write_all(b"x").unwrap();
        w.finish().unwrap();
        let s = inspect(&p).unwrap();
        assert_eq!(s.mc_version, "1.21.1");
        assert_eq!(s.loader, "fabric");
        assert_eq!(s.file_count, 1);
        assert_eq!(s.skipped_server_only, 1);
        assert!(s.has_overrides);
    }
}
