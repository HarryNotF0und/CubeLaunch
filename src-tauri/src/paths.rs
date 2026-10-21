//! On-disk layout. Everything lives under one root so the launcher never touches the
//! system `.minecraft` directory:
//!
//! ```text
//! <root>/
//!   cubelaunch.db                 SQLite (instances, content, accounts, settings, jobs)
//!   instances/<dir>/minecraft/    per-instance game dir (mods, config, saves, ...)
//!   instances/<dir>/natives/      per-instance extracted natives (recreated each launch)
//!   instances/<dir>/backups/      world / config backups
//!   shared/versions|libraries|assets|runtimes   read-only shared caches
//!   cache/meta  cache/tmp  cache/icons
//!   logs/                         launcher logs (redacted)
//! ```

use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
}

impl Paths {
    /// Resolve the data root: `CUBELAUNCH_HOME` env var, else portable mode
    /// (`portable.txt` next to the executable → `<exe dir>/data`), else the OS data dir.
    pub fn resolve() -> Self {
        if let Ok(p) = std::env::var("CUBELAUNCH_HOME")
            && !p.trim().is_empty()
        {
            return Self {
                root: PathBuf::from(p),
            };
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
            && dir.join("portable.txt").exists()
        {
            return Self {
                root: dir.join("data"),
            };
        }
        let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
        Self {
            root: base.join("CubeLaunch"),
        }
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn ensure(&self) -> std::io::Result<()> {
        for d in [
            self.instances_dir(),
            self.versions_dir(),
            self.libraries_dir(),
            self.assets_dir(),
            self.runtimes_dir(),
            self.meta_cache_dir(),
            self.tmp_dir(),
            self.icons_dir(),
            self.logs_dir(),
        ] {
            std::fs::create_dir_all(d)?;
        }
        Ok(())
    }

    pub fn db_file(&self) -> PathBuf {
        self.root.join("cubelaunch.db")
    }
    pub fn instances_dir(&self) -> PathBuf {
        self.root.join("instances")
    }
    pub fn instance_dir(&self, dir_name: &str) -> PathBuf {
        self.instances_dir().join(dir_name)
    }
    pub fn game_dir(&self, dir_name: &str) -> PathBuf {
        self.instance_dir(dir_name).join("minecraft")
    }
    pub fn natives_dir(&self, dir_name: &str) -> PathBuf {
        self.instance_dir(dir_name).join("natives")
    }
    pub fn backups_dir(&self, dir_name: &str) -> PathBuf {
        self.instance_dir(dir_name).join("backups")
    }
    pub fn shared_dir(&self) -> PathBuf {
        self.root.join("shared")
    }
    pub fn versions_dir(&self) -> PathBuf {
        self.shared_dir().join("versions")
    }
    pub fn version_json(&self, id: &str) -> PathBuf {
        self.versions_dir().join(id).join(format!("{id}.json"))
    }
    pub fn version_jar(&self, id: &str) -> PathBuf {
        self.versions_dir().join(id).join(format!("{id}.jar"))
    }
    pub fn libraries_dir(&self) -> PathBuf {
        self.shared_dir().join("libraries")
    }
    pub fn assets_dir(&self) -> PathBuf {
        self.shared_dir().join("assets")
    }
    pub fn runtimes_dir(&self) -> PathBuf {
        self.shared_dir().join("runtimes")
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache")
    }
    pub fn meta_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("meta")
    }
    pub fn tmp_dir(&self) -> PathBuf {
        self.cache_dir().join("tmp")
    }
    pub fn icons_dir(&self) -> PathBuf {
        self.cache_dir().join("icons")
    }
    pub fn logs_dir(&self) -> PathBuf {
        self.root.join("logs")
    }
}

/// Join an untrusted relative path onto `base`, rejecting absolute paths, drive
/// prefixes and any `..` that would escape `base`. Used for archive extraction and
/// modpack file paths.
pub fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.replace('\\', "/");
    if rel.is_empty() || rel.starts_with('/') || rel.contains('\0') {
        return None;
    }
    let mut out = base.to_path_buf();
    let mut depth = 0usize;
    for comp in Path::new(&rel).components() {
        match comp {
            Component::Normal(c) => {
                let s = c.to_string_lossy();
                // Windows: reject `C:` style and alternate data streams.
                if s.contains(':') {
                    return None;
                }
                out.push(c);
                depth += 1;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if depth == 0 {
                    return None;
                }
                out.pop();
                depth -= 1;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if depth == 0 {
        return None;
    }
    Some(out)
}

/// Turn a display name into a folder-safe name. Keeps Unicode (e.g. Chinese) and
/// spaces since the launcher passes paths without a shell.
pub fn sanitize_dir_name(name: &str) -> String {
    const RESERVED: [&str; 22] = [
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    let mut s: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    s = s.trim().trim_end_matches('.').trim().to_string();
    if s.chars().count() > 60 {
        s = s.chars().take(60).collect::<String>().trim().to_string();
    }
    if s.is_empty() || RESERVED.contains(&s.to_uppercase().as_str()) {
        s = format!("instance_{s}");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_join_rejects_traversal() {
        let base = Path::new("/base");
        assert!(safe_join(base, "../etc/passwd").is_none());
        assert!(safe_join(base, "a/../../x").is_none());
        assert!(safe_join(base, "/abs").is_none());
        assert!(safe_join(base, "C:/x").is_none());
        assert!(safe_join(base, "..\\x").is_none());
        assert!(safe_join(base, "").is_none());
        assert!(safe_join(base, "./").is_none());
        assert_eq!(
            safe_join(base, "mods/a.jar").unwrap(),
            base.join("mods").join("a.jar")
        );
        assert_eq!(safe_join(base, "a/../b.txt").unwrap(), base.join("b.txt"));
    }

    #[test]
    fn sanitize_keeps_unicode() {
        assert_eq!(sanitize_dir_name("我的 世界: 1.21"), "我的 世界_ 1.21");
        assert_eq!(sanitize_dir_name("CON"), "instance_CON");
        assert_eq!(sanitize_dir_name("  name. "), "name");
        assert_eq!(sanitize_dir_name(""), "instance_");
    }

    #[test]
    fn instance_paths_are_isolated() {
        let p = Paths::new("/root");
        assert_ne!(p.game_dir("a"), p.game_dir("b"));
        assert!(p.game_dir("a").starts_with(p.instance_dir("a")));
        assert!(!p.libraries_dir().starts_with(p.instances_dir()));
    }
}
