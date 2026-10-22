//! Global settings and per-instance overrides. Instance settings are all `Option`s;
//! `None` means "inherit global". Resetting an override sets it back to `None`.

use crate::db::Db;
use crate::error::{AppError, AppResult};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct MemorySettings {
    /// Max heap in MiB (`-Xmx`).
    pub max_mb: u32,
    /// Initial heap in MiB (`-Xms`), only applied in advanced mode.
    pub min_mb: Option<u32>,
}

impl Default for MemorySettings {
    fn default() -> Self {
        Self {
            max_mb: 4096,
            min_mb: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowSettings {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: bool,
}

impl Default for WindowSettings {
    fn default() -> Self {
        Self {
            width: Some(1280),
            height: Some(720),
            fullscreen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct DownloadSettings {
    pub concurrency: u32,
    /// KiB/s, 0 = unlimited.
    pub speed_limit_kbps: u32,
    pub retries: u32,
    /// `official` or `china` (BMCLAPI + MCIM for metadata and files, official
    /// sources as fallback; files are still verified against metadata hashes).
    pub mirror: String,
}

impl Default for DownloadSettings {
    fn default() -> Self {
        Self {
            concurrency: 8,
            speed_limit_kbps: 0,
            retries: 4,
            mirror: "official".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ProxySettings {
    /// `system` | `none` | `manual`
    pub mode: String,
    /// e.g. `http://127.0.0.1:7890` or `socks5://127.0.0.1:1080`
    pub url: String,
}

impl Default for ProxySettings {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            url: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct GlobalSettings {
    pub language: String,
    /// `system` | `light` | `dark`
    pub theme: String,
    pub java_path: Option<String>,
    pub memory: MemorySettings,
    /// When true, the launcher computes max memory from system RAM and instance type.
    pub auto_memory: bool,
    pub jvm_args: String,
    pub game_args: String,
    pub window: WindowSettings,
    /// `keep` | `minimize` | `hide`
    pub launcher_visibility: String,
    pub restore_on_exit: bool,
    pub download: DownloadSettings,
    pub proxy: ProxySettings,
    /// Azure application (client) ID used for Microsoft login. Not a secret.
    pub msa_client_id: String,
    pub backup_before_launch: bool,
    pub max_backups: u32,
    pub instance_view: String,
    pub show_snapshots: bool,
    pub selected_instance: Option<String>,
}

impl Default for GlobalSettings {
    fn default() -> Self {
        Self {
            language: "zh-CN".into(),
            theme: "system".into(),
            java_path: None,
            memory: MemorySettings::default(),
            auto_memory: true,
            jvm_args: String::new(),
            game_args: String::new(),
            window: WindowSettings::default(),
            launcher_visibility: "minimize".into(),
            restore_on_exit: true,
            download: DownloadSettings::default(),
            proxy: ProxySettings::default(),
            msa_client_id: String::new(),
            backup_before_launch: false,
            max_backups: 5,
            instance_view: "grid".into(),
            show_snapshots: false,
            selected_instance: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct InstanceSettings {
    pub java_path: Option<String>,
    pub memory: Option<MemorySettings>,
    pub jvm_args: Option<String>,
    pub game_args: Option<String>,
    pub window: Option<WindowSettings>,
    pub launcher_visibility: Option<String>,
    pub backup_before_launch: Option<bool>,
    /// Server to join directly on launch (quick play / legacy --server).
    pub join_server: Option<String>,
}

/// Effective (resolved) launch settings.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Effective {
    pub java_path: Option<String>,
    pub memory: MemorySettings,
    pub auto_memory: bool,
    pub jvm_args: String,
    pub game_args: String,
    pub window: WindowSettings,
    pub launcher_visibility: String,
    pub restore_on_exit: bool,
    pub backup_before_launch: bool,
    pub join_server: Option<String>,
}

pub fn effective(g: &GlobalSettings, i: &InstanceSettings) -> Effective {
    Effective {
        java_path: i
            .java_path
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| g.java_path.clone()),
        auto_memory: i.memory.is_none() && g.auto_memory,
        memory: i.memory.clone().unwrap_or_else(|| g.memory.clone()),
        jvm_args: i.jvm_args.clone().unwrap_or_else(|| g.jvm_args.clone()),
        game_args: i.game_args.clone().unwrap_or_else(|| g.game_args.clone()),
        window: i.window.clone().unwrap_or_else(|| g.window.clone()),
        launcher_visibility: i
            .launcher_visibility
            .clone()
            .unwrap_or_else(|| g.launcher_visibility.clone()),
        restore_on_exit: g.restore_on_exit,
        backup_before_launch: i.backup_before_launch.unwrap_or(g.backup_before_launch),
        join_server: i.join_server.clone().filter(|s| !s.trim().is_empty()),
    }
}

const KEY: &str = "global";

pub fn load(db: &Db) -> AppResult<GlobalSettings> {
    let mut s = match db.get_setting(KEY)? {
        Some(s) => serde_json::from_str(&s).unwrap_or_else(|e| {
            tracing::warn!("settings unreadable, using defaults: {e}");
            GlobalSettings::default()
        }),
        None => GlobalSettings::default(),
    };
    // `bmclapi` (files-only mirror in 0.1.0) became the full `china` mirror mode
    s.download.mirror = crate::net::normalize_mirror(&s.download.mirror).to_string();
    Ok(s)
}

pub fn save(db: &Db, s: &GlobalSettings) -> AppResult<()> {
    validate(s)?;
    db.set_setting(KEY, &serde_json::to_string(s)?)
}

pub fn validate(s: &GlobalSettings) -> AppResult<()> {
    validate_memory(&s.memory)?;
    if !(1..=64).contains(&s.download.concurrency) {
        return Err(AppError::invalid("并发下载数需在 1 到 64 之间"));
    }
    if s.download.retries > 10 {
        return Err(AppError::invalid("重试次数不能超过 10"));
    }
    if !["official", "china"].contains(&s.download.mirror.as_str()) {
        return Err(AppError::invalid("下载源只能是官方源或中国大陆镜像"));
    }
    if s.proxy.mode == "manual" {
        let u = url::Url::parse(&s.proxy.url)
            .map_err(|_| AppError::invalid("代理地址格式无效，例如 http://127.0.0.1:7890"))?;
        if !["http", "https", "socks5", "socks5h"].contains(&u.scheme()) {
            return Err(AppError::invalid("代理只支持 http、https、socks5"));
        }
    }
    validate_args(&s.jvm_args, true)?;
    validate_args(&s.game_args, false)?;
    Ok(())
}

pub fn validate_memory(m: &MemorySettings) -> AppResult<()> {
    if m.max_mb < 512 {
        return Err(AppError::invalid("最大内存不能低于 512 MB"));
    }
    if m.max_mb > 1024 * 1024 {
        return Err(AppError::invalid("最大内存数值无效"));
    }
    if let Some(min) = m.min_mb {
        if min > m.max_mb {
            return Err(AppError::invalid("初始内存不能大于最大内存"));
        }
        if min < 128 {
            return Err(AppError::invalid("初始内存不能低于 128 MB"));
        }
    }
    Ok(())
}

/// Reject arguments that would conflict with values the launcher manages.
pub fn validate_args(args: &str, jvm: bool) -> AppResult<()> {
    let parts = crate::launch::args::split_args(args).map_err(AppError::invalid)?;
    for p in &parts {
        if jvm {
            if p.starts_with("-Xmx") || p.starts_with("-Xms") {
                return Err(AppError::invalid(
                    "请使用内存设置调整 -Xmx / -Xms，不要写在 JVM 参数里",
                ));
            }
            if p == "-cp" || p == "-classpath" || p.starts_with("-Djava.library.path") {
                return Err(AppError::invalid(format!(
                    "JVM 参数 {p} 由启动器管理，不能手动设置"
                )));
            }
        } else if [
            "--gameDir",
            "--assetsDir",
            "--accessToken",
            "--uuid",
            "--username",
            "--version",
        ]
        .contains(&p.as_str())
        {
            return Err(AppError::invalid(format!(
                "游戏参数 {p} 由启动器管理，不能手动设置"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_overrides_and_inheritance() {
        let g = GlobalSettings::default();
        let mut i = InstanceSettings::default();
        let e = effective(&g, &i);
        assert_eq!(e.memory.max_mb, 4096);
        assert!(e.auto_memory);
        i.memory = Some(MemorySettings {
            max_mb: 6144,
            min_mb: Some(1024),
        });
        i.jvm_args = Some("-XX:+UseG1GC".into());
        let e = effective(&g, &i);
        assert_eq!(e.memory.max_mb, 6144);
        assert!(!e.auto_memory);
        assert_eq!(e.jvm_args, "-XX:+UseG1GC");
        // reset override
        i.memory = None;
        assert_eq!(effective(&g, &i).memory.max_mb, 4096);
    }

    #[test]
    fn memory_validation() {
        assert!(
            validate_memory(&MemorySettings {
                max_mb: 256,
                min_mb: None
            })
            .is_err()
        );
        assert!(
            validate_memory(&MemorySettings {
                max_mb: 2048,
                min_mb: Some(4096)
            })
            .is_err()
        );
        assert!(
            validate_memory(&MemorySettings {
                max_mb: 4096,
                min_mb: Some(1024)
            })
            .is_ok()
        );
    }

    #[test]
    fn args_validation_blocks_managed_flags() {
        assert!(validate_args("-Xmx8G", true).is_err());
        assert!(validate_args("-cp foo", true).is_err());
        assert!(validate_args("-XX:+UseZGC -Dfoo=\"a b\"", true).is_ok());
        assert!(validate_args("--gameDir x", false).is_err());
        assert!(validate_args("--quickPlayPath x", false).is_ok());
        assert!(validate_args("\"unterminated", true).is_err());
    }

    #[test]
    fn settings_persist_with_unknown_fields() {
        let db = Db::open_in_memory().unwrap();
        let s = GlobalSettings {
            theme: "dark".into(),
            ..Default::default()
        };
        save(&db, &s).unwrap();
        assert_eq!(load(&db).unwrap().theme, "dark");
        // older/newer json with missing + extra fields still loads
        db.set_setting(KEY, r#"{"theme":"light","futureField":1}"#)
            .unwrap();
        let l = load(&db).unwrap();
        assert_eq!(l.theme, "light");
        assert_eq!(l.download.concurrency, 8);
    }
}
