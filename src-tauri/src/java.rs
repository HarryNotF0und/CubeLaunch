//! Java detection, compatibility-based selection and Mojang-distributed runtimes.
//!
//! Detection reads the `release` file of each candidate JAVA_HOME (no process spawn)
//! and only falls back to running `java -XshowSettings:properties -version`.
//! Runtimes are downloaded from Mojang's official Java runtime manifest (the same
//! runtimes the official launcher uses), verified file-by-file with SHA-1.

use crate::download::FileSpec;
use crate::error::{AppError, AppResult};
use crate::meta::mojang::Env;
use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

pub const RUNTIME_MANIFEST: &str = "https://launchermeta.mojang.com/v1/products/java-runtime/2ec0cc96c44e5a76b9c8b7c39df7210883d12871/all.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct JavaInstall {
    /// Path to the java executable used for launching.
    pub path: String,
    pub home: String,
    pub version: String,
    pub major: u32,
    /// `x86_64` | `x86` | `aarch64` | ...
    pub arch: String,
    pub vendor: Option<String>,
    /// `managed` | `system`
    pub source: String,
}

impl JavaInstall {
    pub fn is_64bit(&self) -> bool {
        matches!(self.arch.as_str(), "x86_64" | "aarch64")
    }
}

pub fn exe_name() -> &'static str {
    if cfg!(windows) { "java.exe" } else { "java" }
}

/// Parse a Java version string into its major version.
/// `1.8.0_402` → 8, `17.0.2` → 17, `21` → 21, `25-ea` → 25.
pub fn parse_major(v: &str) -> Option<u32> {
    let v = v.trim().trim_matches('"');
    let mut parts = v.split(|c: char| !c.is_ascii_digit());
    let first: u32 = parts.next()?.parse().ok()?;
    if first == 1 {
        parts.next()?.parse().ok()
    } else {
        Some(first)
    }
}

fn normalize_arch(a: &str) -> String {
    match a.trim().to_lowercase().as_str() {
        "amd64" | "x86_64" | "x64" => "x86_64".into(),
        "x86" | "i386" | "i586" | "i686" => "x86".into(),
        "aarch64" | "arm64" => "aarch64".into(),
        other => other.into(),
    }
}

/// Read `<home>/release`.
fn probe_release(home: &Path) -> Option<(String, String, Option<String>)> {
    let text = std::fs::read_to_string(home.join("release")).ok()?;
    let mut map = HashMap::new();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().trim_matches('"').to_string());
        }
    }
    let version = map.get("JAVA_VERSION")?.clone();
    let arch = map.get("OS_ARCH").cloned().unwrap_or_default();
    let vendor = map.get("IMPLEMENTOR").cloned();
    Some((version, normalize_arch(&arch), vendor))
}

/// Run the executable as a fallback (slower; used when `release` is absent).
fn probe_exec(exe: &Path) -> Option<(String, String, Option<String>)> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["-XshowSettings:properties", "-version"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().ok()?;
    let text =
        String::from_utf8_lossy(&out.stderr).to_string() + &String::from_utf8_lossy(&out.stdout);
    let get = |key: &str| {
        text.lines().find_map(|l| {
            l.trim()
                .strip_prefix(key)
                .map(|r| r.trim_start_matches([' ', '=']).trim().to_string())
        })
    };
    Some((
        get("java.version")?,
        normalize_arch(&get("os.arch").unwrap_or_default()),
        get("java.vendor"),
    ))
}

pub fn probe(exe: &Path, source: &str) -> Option<JavaInstall> {
    if !exe.is_file() {
        return None;
    }
    let bin = exe.parent()?;
    let home = bin.parent()?;
    let (version, arch, vendor) = probe_release(home).or_else(|| probe_exec(exe))?;
    let major = parse_major(&version)?;
    let arch = if arch.is_empty() {
        std::env::consts::ARCH.to_string()
    } else {
        arch
    };
    Some(JavaInstall {
        path: exe.to_string_lossy().to_string(),
        home: home.to_string_lossy().to_string(),
        version,
        major,
        arch,
        vendor,
        source: source.into(),
    })
}

fn candidate_homes() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    if let Ok(h) = std::env::var("JAVA_HOME") {
        v.push(PathBuf::from(h));
    }
    if let Some(path) = std::env::var_os("PATH") {
        for p in std::env::split_paths(&path) {
            if p.join(exe_name()).is_file()
                && let Some(home) = p.parent()
            {
                v.push(home.to_path_buf());
            }
        }
    }
    let mut scan_roots: Vec<PathBuf> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        scan_roots.push(home.join(".jdks"));
        scan_roots.push(home.join(".sdkman").join("candidates").join("java"));
    }
    #[cfg(windows)]
    {
        for var in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"] {
            if let Ok(pf) = std::env::var(var) {
                let pf = PathBuf::from(pf);
                for vendor in [
                    "Java",
                    "Eclipse Adoptium",
                    "Eclipse Foundation",
                    "AdoptOpenJDK",
                    "Zulu",
                    "Microsoft",
                    "BellSoft",
                    "Amazon Corretto",
                    "Semeru",
                    "Liberica",
                    "GraalVM",
                ] {
                    scan_roots.push(pf.join(vendor));
                }
                // Official Minecraft Launcher bundled runtimes
                scan_roots.push(pf.join("Minecraft Launcher").join("runtime"));
            }
        }
        if let Some(local) = dirs::data_local_dir() {
            scan_roots.push(
                local
                    .join("Packages")
                    .join("Microsoft.4297127D64EC6_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Local")
                    .join("runtime"),
            );
        }
        v.extend(registry_homes());
    }
    #[cfg(target_os = "macos")]
    {
        scan_roots.push(PathBuf::from("/Library/Java/JavaVirtualMachines"));
        if let Some(home) = dirs::home_dir() {
            scan_roots.push(home.join("Library/Java/JavaVirtualMachines"));
        }
    }
    #[cfg(target_os = "linux")]
    {
        scan_roots.push(PathBuf::from("/usr/lib/jvm"));
        scan_roots.push(PathBuf::from("/usr/java"));
        scan_roots.push(PathBuf::from("/opt"));
    }
    for root in scan_roots {
        // depth-limited walk: runtime layouts nest the home 1–4 levels deep
        for entry in walkdir::WalkDir::new(&root)
            .max_depth(5)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            if entry.file_type().is_file()
                && entry.file_name() == exe_name()
                && let Some(home) = entry.path().parent().and_then(|b| b.parent())
                && entry
                    .path()
                    .parent()
                    .map(|b| b.ends_with("bin"))
                    .unwrap_or(false)
            {
                v.push(home.to_path_buf());
            }
        }
    }
    v
}

#[cfg(windows)]
fn registry_homes() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::*;
    let mut out = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let roots = [
        r"SOFTWARE\JavaSoft\JDK",
        r"SOFTWARE\JavaSoft\JRE",
        r"SOFTWARE\JavaSoft\Java Runtime Environment",
        r"SOFTWARE\JavaSoft\Java Development Kit",
        r"SOFTWARE\WOW6432Node\JavaSoft\Java Runtime Environment",
        r"SOFTWARE\Eclipse Adoptium\JDK",
        r"SOFTWARE\Eclipse Adoptium\JRE",
        r"SOFTWARE\Azul Systems\Zulu",
        r"SOFTWARE\Microsoft\JDK",
        r"SOFTWARE\BellSoft\Liberica",
    ];
    for root in roots {
        let Ok(k) = hklm.open_subkey(root) else {
            continue;
        };
        for name in k.enum_keys().filter_map(|x| x.ok()) {
            let Ok(sub) = k.open_subkey(&name) else {
                continue;
            };
            if let Ok(home) = sub.get_value::<String, _>("JavaHome") {
                out.push(PathBuf::from(home));
            }
            if let Ok(home) = sub.get_value::<String, _>("InstallationPath") {
                out.push(PathBuf::from(home));
            }
            // Adoptium: <ver>\hotspot\MSI\Path
            for nested in ["hotspot\\MSI", "openj9\\MSI"] {
                if let Ok(n) = sub.open_subkey(nested)
                    && let Ok(home) = n.get_value::<String, _>("Path")
                {
                    out.push(PathBuf::from(home));
                }
            }
        }
    }
    out
}

/// Detect all Java installations (blocking; call from `spawn_blocking`).
pub fn detect_all(paths: &Paths) -> Vec<JavaInstall> {
    let mut found: Vec<JavaInstall> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |exe: PathBuf, source: &str, found: &mut Vec<JavaInstall>| {
        let key = std::fs::canonicalize(&exe).unwrap_or(exe.clone());
        if !seen.insert(key) {
            return;
        }
        if let Some(j) = probe(&exe, source) {
            found.push(j);
        }
    };
    for r in managed_runtimes(paths) {
        add(r, "managed", &mut found);
    }
    for home in candidate_homes() {
        add(home.join("bin").join(exe_name()), "system", &mut found);
    }
    found.sort_by(|a, b| b.major.cmp(&a.major).then(a.source.cmp(&b.source)));
    found
}

fn managed_runtimes(paths: &Paths) -> Vec<PathBuf> {
    let mut v = Vec::new();
    let Ok(rd) = std::fs::read_dir(paths.runtimes_dir()) else {
        return v;
    };
    for e in rd.filter_map(|e| e.ok()) {
        let dir = e.path();
        if !dir.join(".complete").exists() {
            continue;
        }
        if let Some(exe) = runtime_java_exe(&dir) {
            v.push(exe);
        }
    }
    v
}

/// Locate the java executable inside a Mojang runtime directory.
pub fn runtime_java_exe(dir: &Path) -> Option<PathBuf> {
    let direct = dir.join("bin").join(exe_name());
    if direct.is_file() {
        return Some(direct);
    }
    let mac = dir
        .join("jre.bundle")
        .join("Contents")
        .join("Home")
        .join("bin")
        .join("java");
    if mac.is_file() {
        return Some(mac);
    }
    None
}

// ---------------------------------------------------------------------------
// Selection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaRequirement {
    pub required_major: u32,
    /// Inclusive upper bound when newer Java is known to break the version/loader.
    pub max_major: Option<u32>,
    /// Mojang runtime component that satisfies this version, if any.
    pub component: Option<String>,
    pub reason: String,
}

/// Compatibility rules (evidence: Mojang `javaVersion` metadata; Forge ≤ 1.16.5
/// and LaunchWrapper-based setups fail on Java 9+ with the well-known
/// `AppClassLoader cannot be cast to URLClassLoader` error).
pub fn requirement(
    required_major: u32,
    component: Option<String>,
    mc_version: &str,
    loader: &str,
    optifine: bool,
) -> JavaRequirement {
    let legacy = required_major <= 8;
    let (max, reason) = if legacy && (loader == "forge" || optifine) {
        (
            Some(8),
            format!("{mc_version} 的 Forge / OptiFine（LaunchWrapper）只能在 Java 8 上运行"),
        )
    } else if legacy {
        (
            Some(8),
            format!("{mc_version} 需要 Java 8；更高版本可能出现兼容问题"),
        )
    } else {
        (
            None,
            format!("{mc_version} 需要 Java {required_major} 或更高版本（来自官方版本元数据）"),
        )
    };
    JavaRequirement {
        required_major,
        max_major: max,
        component,
        reason,
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaChoice {
    pub java: Option<JavaInstall>,
    pub warnings: Vec<String>,
    /// True when no installed Java fits and a managed runtime should be downloaded.
    pub needs_download: bool,
}

pub fn is_compatible(j: &JavaInstall, req: &JavaRequirement) -> bool {
    j.major >= req.required_major && req.max_major.map(|m| j.major <= m).unwrap_or(true)
}

pub fn select(
    installs: &[JavaInstall],
    req: &JavaRequirement,
    env: &Env,
    preferred: Option<&str>,
) -> JavaChoice {
    let mut warnings = Vec::new();
    if let Some(p) = preferred.filter(|p| !p.is_empty()) {
        match installs
            .iter()
            .find(|j| j.path == p)
            .cloned()
            .or_else(|| probe(Path::new(p), "system"))
        {
            Some(j) => {
                if !is_compatible(&j, req) {
                    warnings.push(format!("所选 Java {} 不满足要求：{}", j.major, req.reason));
                }
                if env.is_64bit() && !j.is_64bit() {
                    warnings.push("所选 Java 为 32 位，最大可用内存约 1.5 GB".into());
                }
                return JavaChoice {
                    java: Some(j),
                    warnings,
                    needs_download: false,
                };
            }
            None => warnings.push(format!("指定的 Java 路径不可用：{p}，已改为自动选择")),
        }
    }
    let mut candidates: Vec<&JavaInstall> =
        installs.iter().filter(|j| is_compatible(j, req)).collect();
    // Prefer: native arch, exact major, then closest major; managed before system on ties.
    candidates.sort_by_key(|j| {
        (
            if j.arch == env.arch || (env.is_64bit() && j.is_64bit()) {
                0
            } else {
                1
            },
            j.major.abs_diff(req.required_major),
            if j.source == "managed" { 0 } else { 1 },
        )
    });
    match candidates.first() {
        Some(j) => {
            if env.is_64bit() && !j.is_64bit() {
                warnings.push("只找到 32 位 Java，内存将受到限制，建议安装 64 位 Java".into());
            }
            JavaChoice {
                java: Some((*j).clone()),
                warnings,
                needs_download: false,
            }
        }
        None => JavaChoice {
            java: None,
            warnings,
            needs_download: true,
        },
    }
}

// ---------------------------------------------------------------------------
// Mojang runtime download
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct RuntimeEntry {
    manifest: crate::meta::mojang::Artifact,
    version: RuntimeVersion,
}

#[derive(Deserialize)]
struct RuntimeVersion {
    name: String,
}

#[derive(Deserialize)]
struct RuntimeManifest {
    files: BTreeMap<String, RuntimeFile>,
}

#[derive(Deserialize)]
struct RuntimeFile {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    executable: bool,
    #[serde(default)]
    downloads: Option<RuntimeDownloads>,
    #[serde(default)]
    target: Option<String>,
}

#[derive(Deserialize)]
struct RuntimeDownloads {
    raw: crate::meta::mojang::Artifact,
}

pub struct RuntimePlan {
    pub dir: PathBuf,
    pub files: Vec<FileSpec>,
    pub executables: Vec<PathBuf>,
    pub links: Vec<(PathBuf, String)>,
    pub version_name: String,
}

pub async fn plan_runtime(
    client: &reqwest::Client,
    paths: &Paths,
    component: &str,
    env: &Env,
) -> AppResult<RuntimePlan> {
    let all: HashMap<String, HashMap<String, Vec<RuntimeEntry>>> =
        crate::net::fetch_json(client, RUNTIME_MANIFEST).await?;
    let platform = env.runtime_platform();
    let entry = all
        .get(platform)
        .and_then(|p| p.get(component))
        .and_then(|v| v.first())
        .ok_or_else(|| {
            AppError::new(
                "java_unavailable",
                format!("官方没有为当前平台（{platform}）提供 Java 运行时 {component}，请手动安装合适的 Java 并在设置中指定"),
            )
        })?;
    let manifest: RuntimeManifest = crate::net::fetch_json(client, &entry.manifest.url).await?;
    let dir = paths.runtimes_dir().join(component);
    let mut files = Vec::new();
    let mut executables = Vec::new();
    let mut links = Vec::new();
    for (rel, f) in &manifest.files {
        let dest = crate::paths::safe_join(&dir, rel).ok_or_else(|| {
            AppError::new("invalid_meta", "运行时清单包含非法路径").with_detail(rel)
        })?;
        match f.kind.as_str() {
            "directory" => {
                std::fs::create_dir_all(&dest)?;
            }
            "file" => {
                let Some(d) = &f.downloads else { continue };
                if f.executable {
                    executables.push(dest.clone());
                }
                files.push(
                    FileSpec::new(d.raw.url.clone(), dest)
                        .sha1(d.raw.sha1.as_deref())
                        .size(d.raw.size),
                );
            }
            "link" => {
                if let Some(t) = &f.target {
                    links.push((dest, t.clone()));
                }
            }
            _ => {}
        }
    }
    Ok(RuntimePlan {
        dir,
        files,
        executables,
        links,
        version_name: entry.version.name.clone(),
    })
}

/// Finalise a downloaded runtime: executable bits, symlinks, completion marker.
pub fn finish_runtime(plan: &RuntimePlan) -> AppResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for e in &plan.executables {
            if let Ok(m) = std::fs::metadata(e) {
                let mut p = m.permissions();
                p.set_mode(0o755);
                std::fs::set_permissions(e, p)?;
            }
        }
        for (link, target) in &plan.links {
            if !link.exists() {
                let _ = std::os::unix::fs::symlink(target, link);
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (&plan.executables, &plan.links);
    }
    std::fs::write(plan.dir.join(".complete"), &plan.version_name)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Memory recommendation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryInfo {
    pub total_mb: u64,
    pub available_mb: u64,
    pub recommended_mb: u32,
    pub max_safe_mb: u32,
}

pub fn system_memory() -> (u64, u64) {
    let mut sys = sysinfo::System::new();
    sys.refresh_memory();
    (
        sys.total_memory() / 1024 / 1024,
        sys.available_memory() / 1024 / 1024,
    )
}

/// Recommend a heap size. Never more than half of physical RAM, always leaves at
/// least 2–4 GB for the OS, and scales with how heavy the instance is.
pub fn recommend_memory(total_mb: u64, modded: bool, mod_count: usize) -> MemoryInfo {
    let reserve = if total_mb >= 16 * 1024 { 4096 } else { 2048 };
    let max_safe = total_mb
        .saturating_sub(reserve)
        .min(total_mb / 2 + total_mb / 4)
        .max(1024) as u32;
    let want: u32 = if !modded {
        if total_mb >= 8 * 1024 { 3072 } else { 2048 }
    } else if mod_count > 150 {
        8192
    } else if mod_count > 60 {
        6144
    } else {
        4096
    };
    let rec = want.min(max_safe).min((total_mb / 2) as u32).max(1024);
    MemoryInfo {
        total_mb,
        available_mb: 0,
        recommended_mb: round_to(rec, 512),
        max_safe_mb: max_safe,
    }
}

fn round_to(v: u32, step: u32) -> u32 {
    (v / step).max(1) * step
}

/// Warnings about a memory configuration.
pub fn memory_warnings(
    max_mb: u32,
    min_mb: Option<u32>,
    total_mb: u64,
    java: Option<&JavaInstall>,
) -> Vec<String> {
    let mut w = Vec::new();
    if total_mb > 0 && max_mb as u64 > total_mb.saturating_sub(1536) {
        w.push(format!(
            "最大内存 {max_mb} MB 接近或超过物理内存（{total_mb} MB），系统可能卡顿或游戏无法启动"
        ));
    } else if total_mb > 0 && (max_mb as u64) * 100 / total_mb > 75 {
        w.push("分配给游戏的内存超过物理内存的 75%，建议降低以留给系统和其他程序".into());
    }
    if let Some(j) = java
        && !j.is_64bit()
        && max_mb > 1536
    {
        w.push("32 位 Java 无法使用超过约 1.5 GB 的内存，游戏可能无法启动".into());
    }
    if let Some(min) = min_mb
        && min > max_mb
    {
        w.push("初始内存大于最大内存，Java 将拒绝启动".into());
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(major: u32, arch: &str, source: &str) -> JavaInstall {
        JavaInstall {
            path: format!("/j{major}{arch}{source}/bin/java"),
            home: String::new(),
            version: major.to_string(),
            major,
            arch: arch.into(),
            vendor: None,
            source: source.into(),
        }
    }

    fn env64() -> Env {
        Env {
            os: "windows".into(),
            os_version: "10.0.26200".into(),
            arch: "x86_64".into(),
            features: Default::default(),
        }
    }

    #[test]
    fn parses_versions() {
        assert_eq!(parse_major("1.8.0_402"), Some(8));
        assert_eq!(parse_major("17.0.2"), Some(17));
        assert_eq!(parse_major("21"), Some(21));
        assert_eq!(parse_major("\"25-ea\""), Some(25));
        assert_eq!(parse_major("abc"), None);
    }

    #[test]
    fn selection_prefers_exact_major_not_newest() {
        let installs = vec![
            j(25, "x86_64", "system"),
            j(21, "x86_64", "system"),
            j(17, "x86_64", "system"),
            j(8, "x86_64", "system"),
        ];
        let req = requirement(17, None, "1.20.1", "fabric", false);
        assert_eq!(
            select(&installs, &req, &env64(), None).java.unwrap().major,
            17
        );
        let req = requirement(21, None, "1.21.1", "neoforge", false);
        assert_eq!(
            select(&installs, &req, &env64(), None).java.unwrap().major,
            21
        );
    }

    #[test]
    fn legacy_forge_requires_java8() {
        let installs = vec![j(21, "x86_64", "system"), j(17, "x86_64", "system")];
        let req = requirement(8, Some("jre-legacy".into()), "1.12.2", "forge", false);
        let c = select(&installs, &req, &env64(), None);
        assert!(c.java.is_none());
        assert!(c.needs_download);
        let installs = vec![
            j(21, "x86_64", "system"),
            j(8, "x86", "system"),
            j(8, "x86_64", "managed"),
        ];
        let c = select(&installs, &req, &env64(), None);
        let chosen = c.java.unwrap();
        assert_eq!(chosen.major, 8);
        assert_eq!(chosen.arch, "x86_64", "prefers 64-bit");
    }

    #[test]
    fn too_old_java_is_rejected_and_preferred_override_warns() {
        let installs = vec![j(17, "x86_64", "system")];
        let req = requirement(21, None, "1.21.1", "vanilla", false);
        assert!(select(&installs, &req, &env64(), None).needs_download);
        let c = select(&installs, &req, &env64(), Some("/j17x86_64system/bin/java"));
        assert_eq!(c.java.unwrap().major, 17);
        assert!(!c.warnings.is_empty());
    }

    #[test]
    fn memory_recommendation_is_bounded() {
        let m = recommend_memory(8 * 1024, false, 0);
        assert!(m.recommended_mb <= 4096 && m.recommended_mb >= 1024);
        let m = recommend_memory(32 * 1024, true, 200);
        assert_eq!(m.recommended_mb, 8192);
        assert!(m.max_safe_mb <= 28 * 1024);
        let m = recommend_memory(4 * 1024, true, 200);
        assert!(
            m.recommended_mb <= 2048,
            "never more than half of RAM: {}",
            m.recommended_mb
        );
        assert!(!memory_warnings(15000, None, 16384, None).is_empty());
        assert!(memory_warnings(4096, None, 16384, None).is_empty());
        assert!(!memory_warnings(4096, None, 16384, Some(&j(8, "x86", "system"))).is_empty());
        assert!(!memory_warnings(2048, Some(4096), 16384, None).is_empty());
    }
}
