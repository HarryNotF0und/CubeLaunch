//! OptiFine. OptiFine is only distributed through optifine.net (ad-supported
//! download pages, no public API), so CubeLaunch never downloads it automatically:
//! the user downloads the jar from the official page and selects it here.
//!
//! * Vanilla instance: standalone install via LaunchWrapper + `optifine.OptiFineTweaker`
//!   (patched library produced by OptiFine's own `optifine.Patcher` when present).
//! * Forge instance: the jar is placed into `mods/` (OptiFine supports Forge for the
//!   Forge builds listed on its download page — the user must check that).
//! * Fabric / NeoForge: refused; recommend Sodium + Iris instead.

use crate::archive;
use crate::error::{AppError, AppResult, Context};
use crate::install;
use crate::instance::{self, Instance};
use crate::meta::mojang::{VersionJson, maven_path};
use crate::state::AppState;
use serde::Serialize;
use std::path::Path;

pub const DOWNLOAD_PAGE: &str = "https://optifine.net/downloads";

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OptiFineInfo {
    pub mc_version: String,
    /// e.g. `HD_U_J1`
    pub edition: String,
    pub has_patcher: bool,
    pub launchwrapper: Option<String>,
}

/// Parse `OptiFine_1.20.1_HD_U_I6.jar` (preview builds: `preview_OptiFine_...`).
pub fn parse_file_name(name: &str) -> Option<(String, String)> {
    let n = name.trim_end_matches(".jar");
    let n = n.strip_prefix("preview_").unwrap_or(n);
    let rest = n.strip_prefix("OptiFine_")?;
    let idx = rest.find("_HD_")?;
    Some((rest[..idx].to_string(), rest[idx + 1..].to_string()))
}

pub fn inspect(jar: &Path) -> AppResult<OptiFineInfo> {
    let entries =
        archive::list_entries(jar).map_err(|_| AppError::invalid("所选文件不是有效的 jar 文件"))?;
    if !entries.iter().any(|e| {
        e.starts_with("optifine/") || e == "Config.class" || e == "net/optifine/Config.class"
    }) {
        return Err(AppError::invalid(
            "所选文件不是 OptiFine（缺少 OptiFine 类文件）",
        ));
    }
    let name = jar
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let (mc, edition) = parse_file_name(&name)
        .ctx("无法从文件名识别 OptiFine 版本，请保持官网下载的原始文件名（例如 OptiFine_1.20.1_HD_U_I6.jar）")?;
    let lw = archive::read_entry(jar, "launchwrapper-of.txt")?
        .map(|b| String::from_utf8_lossy(&b).trim().to_string());
    Ok(OptiFineInfo {
        mc_version: mc,
        edition,
        has_patcher: entries.iter().any(|e| e == "optifine/Patcher.class"),
        launchwrapper: lw,
    })
}

pub fn version_id(mc: &str, edition: &str) -> String {
    format!("{mc}-OptiFine_{edition}")
}

/// Install a user-provided OptiFine jar into an instance (blocking; run off the UI thread).
pub fn install(
    state: &AppState,
    inst: &Instance,
    jar: &Path,
    java: Option<&str>,
) -> AppResult<String> {
    state.ensure_not_running(&inst.id)?;
    let info = inspect(jar)?;
    if info.mc_version != inst.mc_version {
        return Err(AppError::new(
            "incompatible",
            format!(
                "该 OptiFine 适用于 Minecraft {}，与实例版本 {} 不一致",
                info.mc_version, inst.mc_version
            ),
        ));
    }
    match inst.loader.as_str() {
        "fabric" | "neoforge" => {
            return Err(AppError::new(
                "incompatible",
                "OptiFine 不支持 Fabric / NeoForge。建议改为安装 Sodium + Iris（可在“发现”中搜索），它们提供相同的性能与光影功能",
            ));
        }
        "forge" => {
            let dest = state
                .paths
                .game_dir(&inst.dir_name)
                .join("mods")
                .join(jar.file_name().ctx("文件名无效")?);
            std::fs::copy(jar, &dest)?;
            instance::set_optifine(&state.db, &inst.id, Some(&info.edition))?;
            return Ok(format!(
                "已将 OptiFine {} 放入 mods 文件夹。请确认 OptiFine 下载页注明的兼容 Forge 版本与当前 Forge {} 一致，否则游戏可能崩溃",
                info.edition,
                inst.loader_version.clone().unwrap_or_default()
            ));
        }
        _ => {}
    }
    // Standalone (vanilla)
    let paths = &state.paths;
    let mc_jar = paths.version_jar(&inst.mc_version);
    if !mc_jar.exists() {
        return Err(AppError::new(
            "not_installed",
            "请等待原版文件安装完成后再安装 OptiFine",
        ));
    }
    let lib_name = format!("optifine:OptiFine:{}_{}", info.mc_version, info.edition);
    let lib_path = paths
        .libraries_dir()
        .join(maven_path(&lib_name).ctx("坐标无效")?);
    std::fs::create_dir_all(lib_path.parent().ctx("路径无效")?)?;
    if info.has_patcher {
        let java = java.ctx("需要 Java 才能运行 OptiFine 的 Patcher")?;
        let mut cmd = std::process::Command::new(java);
        cmd.args([
            "-cp",
            &jar.to_string_lossy(),
            "optifine.Patcher",
            &mc_jar.to_string_lossy(),
            &jar.to_string_lossy(),
            &lib_path.to_string_lossy(),
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd
            .output()
            .map_err(|e| AppError::new("java", "无法运行 OptiFine Patcher").with_detail(e))?;
        if !out.status.success() || !lib_path.exists() {
            return Err(AppError::new("installer", "OptiFine Patcher 运行失败")
                .with_detail(String::from_utf8_lossy(&out.stderr)));
        }
    } else {
        std::fs::copy(jar, &lib_path)?;
    }
    let lw_lib = match &info.launchwrapper {
        Some(v) => {
            let name = format!("optifine:launchwrapper-of:{v}");
            let p = paths
                .libraries_dir()
                .join(maven_path(&name).ctx("坐标无效")?);
            archive::extract_entry(jar, &format!("launchwrapper-of-{v}.jar"), &p)?;
            serde_json::json!({"name": name})
        }
        None => {
            serde_json::json!({"name": "net.minecraft:launchwrapper:1.12", "url": "https://libraries.minecraft.net/"})
        }
    };
    let parent = install::read_version(paths, &inst.mc_version)?;
    let id = version_id(&inst.mc_version, &info.edition);
    let mut v = serde_json::json!({
        "id": id,
        "inheritsFrom": inst.mc_version,
        "type": "release",
        "mainClass": "net.minecraft.launchwrapper.Launch",
        "libraries": [{"name": lib_name}, lw_lib],
    });
    if parent.arguments.is_some() {
        v["arguments"] =
            serde_json::json!({"game": ["--tweakClass", "optifine.OptiFineTweaker"], "jvm": []});
    } else {
        let base = parent.minecraft_arguments.clone().unwrap_or_default();
        v["minecraftArguments"] =
            serde_json::Value::String(format!("{base} --tweakClass optifine.OptiFineTweaker"));
    }
    let _: VersionJson = serde_json::from_value(v.clone())?;
    let p = paths.version_json(&id);
    std::fs::create_dir_all(p.parent().ctx("路径无效")?)?;
    std::fs::write(&p, serde_json::to_vec_pretty(&v)?)?;
    instance::set_optifine(&state.db, &inst.id, Some(&info.edition))?;
    Ok(format!(
        "已安装 OptiFine {}（独立模式）。启动器将补全 LaunchWrapper 等文件",
        info.edition
    ))
}

/// Remove OptiFine from an instance.
pub fn uninstall(state: &AppState, inst: &Instance) -> AppResult<()> {
    state.ensure_not_running(&inst.id)?;
    if inst.loader == "forge" {
        let mods = state.paths.game_dir(&inst.dir_name).join("mods");
        if let Ok(rd) = std::fs::read_dir(&mods) {
            for e in rd.filter_map(|e| e.ok()) {
                let n = e.file_name().to_string_lossy().to_string();
                if n.contains("OptiFine_") {
                    std::fs::remove_file(e.path())?;
                }
            }
        }
    }
    instance::set_optifine(&state.db, &inst.id, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        assert_eq!(
            parse_file_name("OptiFine_1.20.1_HD_U_I6.jar"),
            Some(("1.20.1".into(), "HD_U_I6".into()))
        );
        assert_eq!(
            parse_file_name("preview_OptiFine_1.21.1_HD_U_J1_pre9.jar"),
            Some(("1.21.1".into(), "HD_U_J1_pre9".into()))
        );
        assert_eq!(parse_file_name("sodium.jar"), None);
        assert_eq!(version_id("1.20.1", "HD_U_I6"), "1.20.1-OptiFine_HD_U_I6");
    }
}
