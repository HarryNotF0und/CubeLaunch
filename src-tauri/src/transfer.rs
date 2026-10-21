//! Instance export/import (CubeLaunch zip format) and importing instances from
//! other launchers (official launcher, Prism/MultiMC, HMCL). Imports always scan
//! first and show what was found; copying only reads from the source.

use crate::archive;
use crate::content::local::{self, Installed};
use crate::db::now;
use crate::error::{AppError, AppResult, Context};
use crate::instance::{self, CopyOptions, Instance, NewInstance};
use crate::state::AppState;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const MANIFEST: &str = "cubelaunch-instance.json";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportManifest {
    format_version: u32,
    name: String,
    mc_version: String,
    loader: String,
    loader_version: Option<String>,
    group: Option<String>,
    settings: crate::settings::InstanceSettings,
    content: Vec<Installed>,
}

pub fn export_instance(
    state: &AppState,
    inst: &Instance,
    dest: &Path,
    o: &CopyOptions,
) -> AppResult<()> {
    use std::io::Write;
    let game = state.paths.game_dir(&inst.dir_name);
    let content = local::records(&state.db, &inst.id, None)?;
    let m = ExportManifest {
        format_version: 1,
        name: inst.name.clone(),
        mc_version: inst.mc_version.clone(),
        loader: inst.loader.clone(),
        loader_version: inst.loader_version.clone(),
        group: inst.group.clone(),
        settings: crate::settings::InstanceSettings {
            java_path: None,
            ..inst.settings.clone()
        },
        content,
    };
    let tmp = crate::download::part_path(dest);
    let mut w = zip::ZipWriter::new(std::fs::File::create(&tmp)?);
    w.start_file(MANIFEST, zip::write::SimpleFileOptions::default())?;
    w.write_all(&serde_json::to_vec_pretty(&m)?)?;
    archive::add_dir(&mut w, &game, "minecraft", &|rel| {
        !instance::is_excluded(rel, o)
    })?;
    w.finish()?;
    std::fs::rename(&tmp, dest)?;
    Ok(())
}

pub fn import_instance_zip(
    state: &AppState,
    zip: &Path,
    name: Option<String>,
) -> AppResult<Instance> {
    let b = archive::read_entry(zip, MANIFEST)?.ctx("不是 CubeLaunch 导出的实例文件")?;
    let m: ExportManifest = serde_json::from_slice(&b)?;
    let inst = instance::create(
        &state.db,
        &state.paths,
        &NewInstance {
            name: name
                .filter(|n| !n.trim().is_empty())
                .unwrap_or(m.name.clone()),
            mc_version: m.mc_version.clone(),
            loader: m.loader.clone(),
            loader_version: m.loader_version.clone(),
            group: m.group.clone(),
            icon: None,
        },
    )?;
    let game = state.paths.game_dir(&inst.dir_name);
    if let Err(e) = archive::extract(zip, &game, Some("minecraft/"), &[]) {
        let _ = instance::delete(&state.db, &state.paths, &inst.id);
        return Err(e);
    }
    instance::update(
        &state.db,
        &inst.id,
        &instance::InstancePatch {
            settings: Some(m.settings),
            ..Default::default()
        },
    )?;
    for mut c in m.content {
        c.instance_id = inst.id.clone();
        c.installed_at = now();
        let _ = local::insert(&state.db, &c);
    }
    instance::get(&state.db, &inst.id)
}

// ---------------------------------------------------------------------------
// Other launchers
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// `official` | `prism` | `multimc` | `hmcl`
    pub launcher: String,
    pub name: String,
    pub game_dir: String,
    pub mc_version: Option<String>,
    pub loader: String,
    pub loader_version: Option<String>,
    pub mods: usize,
    pub saves: usize,
    pub size_bytes: u64,
    /// Why the candidate cannot be imported automatically, if so.
    pub problem: Option<String>,
}

fn count(p: &Path) -> usize {
    std::fs::read_dir(p).map(|r| r.count()).unwrap_or(0)
}

/// Parse loader info from a launcher version id / json.
pub fn parse_version_id(
    id: &str,
    json: Option<&serde_json::Value>,
) -> (Option<String>, String, Option<String>) {
    // fabric-loader-0.16.10-1.21.1
    if let Some(rest) = id.strip_prefix("fabric-loader-")
        && let Some((lv, mc)) = rest.split_once('-')
    {
        return (Some(mc.into()), "fabric".into(), Some(lv.into()));
    }
    // 1.21.1-forge-52.1.20 / 1.20.1-forge-47.2.0
    if let Some((mc, lv)) = id.split_once("-forge-") {
        return (Some(mc.into()), "forge".into(), Some(lv.into()));
    }
    // neoforge-21.1.264
    if let Some(lv) = id.strip_prefix("neoforge-") {
        return (
            crate::meta::loaders::neoforge_mc_version(lv),
            "neoforge".into(),
            Some(lv.into()),
        );
    }
    // HMCL custom names: inspect libraries
    if let Some(j) = json {
        let mc = j
            .get("inheritsFrom")
            .and_then(|x| x.as_str())
            .map(String::from)
            .or_else(|| {
                j.get("clientVersion")
                    .and_then(|x| x.as_str())
                    .map(String::from)
            });
        let libs: Vec<String> = j
            .get("libraries")
            .and_then(|l| l.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|l| l.get("name").and_then(|n| n.as_str()).map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        for l in &libs {
            if let Some(v) = l.strip_prefix("net.fabricmc:fabric-loader:") {
                return (mc, "fabric".into(), Some(v.into()));
            }
            if let Some(v) = l.strip_prefix("net.neoforged:neoforge:") {
                return (
                    mc.or_else(|| {
                        crate::meta::loaders::neoforge_mc_version(v.split(':').next().unwrap_or(v))
                    }),
                    "neoforge".into(),
                    Some(v.split(':').next().unwrap_or(v).into()),
                );
            }
            if let Some(v) = l.strip_prefix("net.minecraftforge:forge:") {
                let full = v.split(':').next().unwrap_or(v);
                if let Some((m, lv)) = full.split_once('-') {
                    return (Some(m.into()), "forge".into(), Some(lv.into()));
                }
            }
        }
        if mc.is_some() {
            return (mc, "vanilla".into(), None);
        }
    }
    (Some(id.into()), "vanilla".into(), None)
}

fn official_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        dirs::config_dir().map(|d| d.join(".minecraft"))
    } else if cfg!(target_os = "macos") {
        dirs::data_dir().map(|d| d.join("minecraft"))
    } else {
        dirs::home_dir().map(|d| d.join(".minecraft"))
    }
}

pub fn scan_launchers(extra: Option<&Path>) -> Vec<Candidate> {
    let mut out = Vec::new();
    if let Some(mc) = official_dir().filter(|d| d.is_dir()) {
        scan_dot_minecraft(&mc, "official", &mut out);
    }
    let mut prism_roots = Vec::new();
    if let Some(d) = dirs::data_dir() {
        prism_roots.push((d.join("PrismLauncher").join("instances"), "prism"));
        prism_roots.push((d.join("MultiMC").join("instances"), "multimc"));
    }
    if let Some(p) = extra {
        if p.join("instances").is_dir() {
            prism_roots.push((p.join("instances"), "prism"));
        } else if p.join("versions").is_dir() {
            scan_dot_minecraft(p, "hmcl", &mut out);
        }
    }
    for (root, kind) in prism_roots {
        let Ok(rd) = std::fs::read_dir(&root) else {
            continue;
        };
        for e in rd.filter_map(|e| e.ok()) {
            let dir = e.path();
            let Ok(cfg) = std::fs::read_to_string(dir.join("instance.cfg")) else {
                continue;
            };
            let name = cfg
                .lines()
                .find_map(|l| l.strip_prefix("name="))
                .unwrap_or("")
                .to_string();
            let game = [".minecraft", "minecraft"]
                .iter()
                .map(|s| dir.join(s))
                .find(|p| p.is_dir())
                .unwrap_or(dir.join(".minecraft"));
            let pack: serde_json::Value = std::fs::read(dir.join("mmc-pack.json"))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let comps = pack
                .get("components")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default();
            let ver = |uid: &str| {
                comps
                    .iter()
                    .find(|c| c.get("uid").and_then(|u| u.as_str()) == Some(uid))
                    .and_then(|c| c.get("version").and_then(|v| v.as_str()).map(String::from))
            };
            let mc = ver("net.minecraft");
            let (loader, lv) = if let Some(v) = ver("net.fabricmc.fabric-loader") {
                ("fabric", Some(v))
            } else if let Some(v) = ver("net.neoforged") {
                ("neoforge", Some(v))
            } else if let Some(v) = ver("net.minecraftforge") {
                ("forge", Some(v))
            } else if ver("org.quiltmc.quilt-loader").is_some() {
                ("quilt", None)
            } else {
                ("vanilla", None)
            };
            out.push(Candidate {
                launcher: kind.into(),
                name: if name.is_empty() {
                    e.file_name().to_string_lossy().into()
                } else {
                    name
                },
                mods: count(&game.join("mods")),
                saves: count(&game.join("saves")),
                size_bytes: 0,
                game_dir: game.to_string_lossy().into(),
                mc_version: mc,
                problem: if loader == "quilt" {
                    Some("Quilt 实例暂不支持".into())
                } else {
                    None
                },
                loader: loader.into(),
                loader_version: lv,
            });
        }
    }
    out
}

fn scan_dot_minecraft(mc: &Path, launcher: &str, out: &mut Vec<Candidate>) {
    // Versions with their own mods/saves folders (HMCL / official "version isolation")
    if let Ok(rd) = std::fs::read_dir(mc.join("versions")) {
        for e in rd.filter_map(|e| e.ok()) {
            let dir = e.path();
            let id = e.file_name().to_string_lossy().to_string();
            let json: Option<serde_json::Value> = std::fs::read(dir.join(format!("{id}.json")))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok());
            if json.is_none() {
                continue;
            }
            let isolated = dir.join("mods").is_dir() || dir.join("saves").is_dir();
            if !isolated {
                continue;
            }
            let (mcv, loader, lv) = parse_version_id(&id, json.as_ref());
            out.push(Candidate {
                launcher: if launcher == "official" {
                    "hmcl".into()
                } else {
                    launcher.into()
                },
                name: id.clone(),
                game_dir: dir.to_string_lossy().into(),
                mc_version: mcv,
                loader,
                loader_version: lv,
                mods: count(&dir.join("mods")),
                saves: count(&dir.join("saves")),
                size_bytes: 0,
                problem: None,
            });
        }
    }
    // Shared .minecraft (official launcher default profile)
    if mc.join("saves").is_dir() || mc.join("mods").is_dir() {
        let profiles: serde_json::Value = std::fs::read(mc.join("launcher_profiles.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let last = profiles
            .get("profiles")
            .and_then(|p| p.as_object())
            .and_then(|o| {
                o.values()
                    .filter(|p| p.get("gameDir").is_none())
                    .filter_map(|p| p.get("lastVersionId").and_then(|v| v.as_str()))
                    .find(|v| !v.starts_with("latest-"))
            })
            .map(String::from);
        let (mcv, loader, lv) = match &last {
            Some(id) => {
                let json: Option<serde_json::Value> =
                    std::fs::read(mc.join("versions").join(id).join(format!("{id}.json")))
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok());
                parse_version_id(id, json.as_ref())
            }
            None => (None, "vanilla".into(), None),
        };
        out.push(Candidate {
            launcher: launcher.into(),
            name: ".minecraft".into(),
            game_dir: mc.to_string_lossy().into(),
            problem: if mcv.is_none() {
                Some("无法确定 Minecraft 版本，请导入后手动选择".into())
            } else {
                None
            },
            mc_version: mcv,
            loader,
            loader_version: lv,
            mods: count(&mc.join("mods")),
            saves: count(&mc.join("saves")),
            size_bytes: 0,
        });
    }
}

/// Files/folders copied from another launcher's game dir (never launcher internals).
fn import_filter(rel: &str, o: &CopyOptions) -> bool {
    let top = rel.split('/').next().unwrap_or("");
    const SKIP: &[&str] = &[
        "versions",
        "libraries",
        "assets",
        "runtime",
        "webcache2",
        "launcher_accounts.json",
        "launcher_profiles.json",
        "launcher_log.txt",
        "natives",
        "bin",
        "cache",
    ];
    if SKIP.contains(&top) || top.starts_with("launcher_") {
        return false;
    }
    !instance::is_excluded(rel, o)
}

pub fn import_candidate(state: &AppState, c: &Candidate, o: &CopyOptions) -> AppResult<Instance> {
    let mc = c.mc_version.clone().ctx("该实例缺少 Minecraft 版本信息")?;
    if c.loader == "quilt" {
        return Err(AppError::new(
            "unsupported_loader",
            "Quilt 实例暂不支持导入",
        ));
    }
    let src = PathBuf::from(&c.game_dir);
    if !src.is_dir() {
        return Err(AppError::not_found("源目录不存在"));
    }
    let inst = instance::create(
        &state.db,
        &state.paths,
        &NewInstance {
            name: if o.name.trim().is_empty() {
                c.name.clone()
            } else {
                o.name.clone()
            },
            mc_version: mc,
            loader: if c.loader_version.is_some() {
                c.loader.clone()
            } else {
                "vanilla".into()
            },
            loader_version: c.loader_version.clone(),
            group: Some("已导入".into()),
            icon: None,
        },
    )?;
    let game = state.paths.game_dir(&inst.dir_name);
    if let Err(e) = instance::copy_tree(&src, &game, &|rel| import_filter(rel, o)) {
        let _ = instance::delete(&state.db, &state.paths, &inst.id);
        return Err(e);
    }
    Ok(inst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_launcher_version_ids() {
        assert_eq!(
            parse_version_id("fabric-loader-0.16.10-1.21.1", None),
            (
                Some("1.21.1".into()),
                "fabric".into(),
                Some("0.16.10".into())
            )
        );
        assert_eq!(
            parse_version_id("1.20.1-forge-47.2.0", None),
            (Some("1.20.1".into()), "forge".into(), Some("47.2.0".into()))
        );
        assert_eq!(
            parse_version_id("neoforge-21.1.264", None),
            (
                Some("1.21.1".into()),
                "neoforge".into(),
                Some("21.1.264".into())
            )
        );
        assert_eq!(parse_version_id("1.21.1", None).1, "vanilla");
        let j: serde_json::Value = serde_json::from_str(r#"{"inheritsFrom":"1.21.1","libraries":[{"name":"net.fabricmc:fabric-loader:0.17.2"}]}"#).unwrap();
        assert_eq!(
            parse_version_id("我的整合包", Some(&j)),
            (
                Some("1.21.1".into()),
                "fabric".into(),
                Some("0.17.2".into())
            )
        );
    }

    #[test]
    fn import_filter_skips_launcher_internals() {
        let o = CopyOptions {
            name: String::new(),
            include_saves: true,
            include_screenshots: false,
            include_logs: false,
        };
        assert!(import_filter("mods/a.jar", &o));
        assert!(import_filter("saves/w/level.dat", &o));
        assert!(import_filter("options.txt", &o));
        assert!(!import_filter("versions/1.21.1/1.21.1.jar", &o));
        assert!(!import_filter("launcher_accounts.json", &o));
        assert!(!import_filter("screenshots/a.png", &o));
    }

    #[test]
    fn export_import_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        let st = AppState::init(crate::paths::Paths::new(d.path().join("root"))).unwrap();
        let inst = instance::create(
            &st.db,
            &st.paths,
            &NewInstance {
                name: "E".into(),
                mc_version: "1.21.1".into(),
                loader: "vanilla".into(),
                loader_version: None,
                group: None,
                icon: None,
            },
        )
        .unwrap();
        let g = st.paths.game_dir(&inst.dir_name);
        std::fs::write(g.join("options.txt"), b"fov:90").unwrap();
        std::fs::create_dir_all(g.join("saves/W")).unwrap();
        std::fs::write(g.join("saves/W/level.dat"), b"l").unwrap();
        let out = d.path().join("e.zip");
        export_instance(
            &st,
            &inst,
            &out,
            &CopyOptions {
                name: String::new(),
                include_saves: false,
                include_screenshots: false,
                include_logs: false,
            },
        )
        .unwrap();
        let imp = import_instance_zip(&st, &out, Some("导入的".into())).unwrap();
        let g2 = st.paths.game_dir(&imp.dir_name);
        assert_eq!(std::fs::read(g2.join("options.txt")).unwrap(), b"fov:90");
        assert!(!g2.join("saves/W").exists());
        assert_eq!(imp.mc_version, "1.21.1");
    }
}
