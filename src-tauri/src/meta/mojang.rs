//! Official Minecraft metadata: version manifest, version JSON (incl. `inheritsFrom`
//! used by loaders), platform rules, libraries, natives and asset indexes.
//! Format reference: piston-meta.mojang.com version JSONs (checked 2026-10 against 26.3,
//! 1.21.1, 1.12.2 and 1.7.10; includes `default-user-jvm` and `os.versionRange`).

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MANIFEST_URL: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const LIBRARIES_URL: &str = "https://libraries.minecraft.net/";
pub const RESOURCES_URL: &str = "https://resources.download.minecraft.net";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub latest: Latest,
    pub versions: Vec<ManifestEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Latest {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    #[serde(default)]
    pub sha1: Option<String>,
    pub release_time: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionJson {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inherits_from: Option<String>,
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub main_class: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minecraft_arguments: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arguments: Option<Arguments>,
    #[serde(default)]
    pub libraries: Vec<Library>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset_index: Option<AssetIndexRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assets: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<HashMap<String, Artifact>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub java_version: Option<JavaVersionReq>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logging: Option<Logging>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_time: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Arguments {
    #[serde(default)]
    pub game: Vec<Argument>,
    #[serde(default)]
    pub jvm: Vec<Argument>,
    #[serde(
        default,
        rename = "default-user-jvm",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub default_user_jvm: Vec<Argument>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Argument {
    Plain(String),
    Ruled {
        #[serde(default)]
        rules: Vec<Rule>,
        value: ArgValue,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ArgValue {
    One(String),
    Many(Vec<String>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rule {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<OsRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub features: Option<HashMap<String, bool>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
    #[serde(
        default,
        rename = "versionRange",
        skip_serializing_if = "Option::is_none"
    )]
    pub version_range: Option<VersionRange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VersionRange {
    #[serde(default)]
    pub min: Option<String>,
    #[serde(default)]
    pub max: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Library {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<LibDownloads>,
    /// Maven repository base (Fabric / legacy Forge style libraries).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<Rule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub natives: Option<HashMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extract: Option<Extract>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LibDownloads {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<Artifact>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifiers: Option<HashMap<String, Artifact>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Artifact {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Extract {
    #[serde(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetIndexRef {
    pub id: String,
    pub url: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub total_size: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JavaVersionReq {
    #[serde(default)]
    pub component: Option<String>,
    pub major_version: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Logging {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<LoggingClient>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingClient {
    pub argument: String,
    pub file: Artifact,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetIndex {
    pub objects: HashMap<String, AssetObject>,
    #[serde(default, rename = "virtual")]
    pub is_virtual: bool,
    #[serde(default)]
    pub map_to_resources: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

impl AssetObject {
    pub fn rel_path(&self) -> String {
        format!("{}/{}", &self.hash[..2.min(self.hash.len())], self.hash)
    }
}

// ---------------------------------------------------------------------------
// Platform environment and rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct Env {
    /// `windows` | `osx` | `linux`
    pub os: String,
    /// e.g. `10.0.26200`
    pub os_version: String,
    /// `x86_64` | `x86` | `aarch64` | `arm`
    pub arch: String,
    pub features: HashMap<String, bool>,
}

impl Env {
    pub fn current() -> Self {
        let os = match std::env::consts::OS {
            "windows" => "windows",
            "macos" => "osx",
            _ => "linux",
        }
        .to_string();
        Self {
            os,
            os_version: os_version(),
            arch: std::env::consts::ARCH.to_string(),
            features: HashMap::new(),
        }
    }

    pub fn is_64bit(&self) -> bool {
        matches!(self.arch.as_str(), "x86_64" | "aarch64")
    }

    /// Value for `${arch}` in legacy natives classifiers.
    pub fn arch_bits(&self) -> &'static str {
        if self.is_64bit() { "64" } else { "32" }
    }

    /// Key used in Mojang's Java runtime manifest.
    pub fn runtime_platform(&self) -> &'static str {
        match (self.os.as_str(), self.arch.as_str()) {
            ("windows", "x86_64") => "windows-x64",
            ("windows", "aarch64") => "windows-arm64",
            ("windows", _) => "windows-x86",
            ("osx", "aarch64") => "mac-os-arm64",
            ("osx", _) => "mac-os",
            ("linux", "x86") => "linux-i386",
            _ => "linux",
        }
    }
}

fn os_version() -> String {
    sysinfo::System::kernel_version()
        .map(|k| {
            // Windows reports the build number only (e.g. "26200"); prefix the NT version.
            if cfg!(windows) && !k.contains('.') {
                let major = sysinfo::System::os_version().unwrap_or_default();
                let major = if major.starts_with("11") || major.starts_with("10") {
                    "10.0"
                } else {
                    "6.1"
                };
                format!("{major}.{k}")
            } else {
                k
            }
        })
        .unwrap_or_default()
}

/// Compare dotted numeric versions. Non-numeric parts compare as 0.
pub fn cmp_dotted(a: &str, b: &str) -> std::cmp::Ordering {
    let pa: Vec<u64> = a
        .split(['.', '-', '_'])
        .map(|x| x.parse().unwrap_or(0))
        .collect();
    let pb: Vec<u64> = b
        .split(['.', '-', '_'])
        .map(|x| x.parse().unwrap_or(0))
        .collect();
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (
            pa.get(i).copied().unwrap_or(0),
            pb.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

fn os_rule_matches(r: &OsRule, env: &Env) -> bool {
    if let Some(n) = &r.name
        && n != &env.os
    {
        return false;
    }
    if let Some(a) = &r.arch {
        let ok = match a.as_str() {
            "x86" => env.arch == "x86",
            "x86_64" | "amd64" => env.arch == "x86_64",
            "arm64" | "aarch64" => env.arch == "aarch64",
            other => other == env.arch,
        };
        if !ok {
            return false;
        }
    }
    if let Some(v) = &r.version {
        match regex::Regex::new(v) {
            Ok(re) => {
                if !re.is_match(&env.os_version) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    if let Some(range) = &r.version_range {
        if let Some(min) = &range.min
            && cmp_dotted(&env.os_version, min) == std::cmp::Ordering::Less
        {
            return false;
        }
        if let Some(max) = &range.max
            && cmp_dotted(&env.os_version, max) != std::cmp::Ordering::Less
        {
            return false;
        }
    }
    true
}

/// Mojang rule semantics: no rules → allowed; otherwise start disallowed and let the
/// last matching rule decide.
pub fn rules_allow(rules: Option<&[Rule]>, env: &Env) -> bool {
    let Some(rules) = rules else { return true };
    if rules.is_empty() {
        return true;
    }
    let mut allowed = false;
    for r in rules {
        let mut matches = true;
        if let Some(os) = &r.os {
            matches &= os_rule_matches(os, env);
        }
        if let Some(f) = &r.features {
            for (k, v) in f {
                if env.features.get(k).copied().unwrap_or(false) != *v {
                    matches = false;
                }
            }
        }
        if matches {
            allowed = r.action == "allow";
        }
    }
    allowed
}

pub fn flatten_args(args: &[Argument], env: &Env) -> Vec<String> {
    let mut out = Vec::new();
    for a in args {
        match a {
            Argument::Plain(s) => out.push(s.clone()),
            Argument::Ruled { rules, value } => {
                if rules_allow(Some(rules), env) {
                    match value {
                        ArgValue::One(s) => out.push(s.clone()),
                        ArgValue::Many(v) => out.extend(v.iter().cloned()),
                    }
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Maven coordinates
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Coord {
    pub group: String,
    pub artifact: String,
    pub version: String,
    pub classifier: Option<String>,
    pub ext: String,
}

impl Coord {
    pub fn parse(name: &str) -> Option<Self> {
        let (main, ext) = match name.split_once('@') {
            Some((m, e)) => (m, e.to_string()),
            None => (name, "jar".to_string()),
        };
        let parts: Vec<&str> = main.split(':').collect();
        if parts.len() < 3 || parts.iter().any(|p| p.is_empty()) {
            return None;
        }
        Some(Self {
            group: parts[0].into(),
            artifact: parts[1].into(),
            version: parts[2].into(),
            classifier: parts.get(3).map(|s| s.to_string()),
            ext,
        })
    }

    pub fn path(&self) -> String {
        let cls = self
            .classifier
            .as_ref()
            .map(|c| format!("-{c}"))
            .unwrap_or_default();
        format!(
            "{}/{}/{}/{}-{}{}.{}",
            self.group.replace('.', "/"),
            self.artifact,
            self.version,
            self.artifact,
            self.version,
            cls,
            self.ext
        )
    }

    /// Identity used to de-duplicate libraries across inherited versions.
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.group,
            self.artifact,
            self.classifier.as_deref().unwrap_or("")
        )
    }
}

pub fn maven_path(name: &str) -> Option<String> {
    Coord::parse(name).map(|c| c.path())
}

/// A library resolved for the current platform.
#[derive(Debug, Clone)]
pub struct ResolvedLib {
    pub name: String,
    /// Relative path under the libraries dir.
    pub path: String,
    /// Empty when the file is generated locally (e.g. Forge processors).
    pub url: String,
    pub sha1: Option<String>,
    pub size: Option<u64>,
    /// Legacy native jar to extract (not put on the classpath).
    pub is_native: bool,
    pub extract_exclude: Vec<String>,
}

pub fn resolve_library(lib: &Library, env: &Env) -> Vec<ResolvedLib> {
    if !rules_allow(lib.rules.as_deref(), env) {
        return vec![];
    }
    let mut out = Vec::new();
    // Legacy natives: classifier chosen from `natives` map, extracted at launch.
    if let Some(natives) = &lib.natives {
        if let Some(cls) = natives.get(&env.os) {
            let cls = cls.replace("${arch}", env.arch_bits());
            let art = lib
                .downloads
                .as_ref()
                .and_then(|d| d.classifiers.as_ref())
                .and_then(|c| c.get(&cls));
            let coord = Coord::parse(&lib.name).map(|mut c| {
                c.classifier = Some(cls.clone());
                c
            });
            if let Some(coord) = coord {
                let path = art
                    .and_then(|a| a.path.clone())
                    .unwrap_or_else(|| coord.path());
                let url = match art {
                    Some(a) => a.url.clone(),
                    None => format!(
                        "{}{}",
                        lib.url.clone().unwrap_or_else(|| LIBRARIES_URL.into()),
                        coord.path()
                    ),
                };
                out.push(ResolvedLib {
                    name: format!("{}:{}", lib.name, cls),
                    path,
                    url,
                    sha1: art.and_then(|a| a.sha1.clone()),
                    size: art.and_then(|a| a.size),
                    is_native: true,
                    extract_exclude: lib
                        .extract
                        .as_ref()
                        .map(|e| e.exclude.clone())
                        .unwrap_or_default(),
                });
            }
        }
        // Libraries with natives may also carry a main artifact (e.g. lwjgl-platform has none).
        if lib
            .downloads
            .as_ref()
            .and_then(|d| d.artifact.as_ref())
            .is_none()
        {
            return out;
        }
    }
    let art = lib.downloads.as_ref().and_then(|d| d.artifact.as_ref());
    let Some(path) = art
        .and_then(|a| a.path.clone())
        .or_else(|| maven_path(&lib.name))
    else {
        return out;
    };
    let url = match art {
        Some(a) => a.url.clone(),
        None => {
            let mut base = lib.url.clone().unwrap_or_else(|| LIBRARIES_URL.into());
            if !base.ends_with('/') {
                base.push('/');
            }
            format!("{base}{path}")
        }
    };
    out.push(ResolvedLib {
        name: lib.name.clone(),
        path,
        url,
        sha1: art
            .and_then(|a| a.sha1.clone())
            .or_else(|| lib.sha1.clone()),
        size: art.and_then(|a| a.size).or(lib.size),
        is_native: false,
        extract_exclude: vec![],
    });
    out
}

/// Merge a child version (loader) onto its parent. Child libraries come first and
/// override parent libraries with the same group:artifact:classifier.
pub fn merge(child: &VersionJson, parent: &VersionJson) -> VersionJson {
    let mut seen = std::collections::HashSet::new();
    let mut libraries = Vec::new();
    for l in child.libraries.iter().chain(parent.libraries.iter()) {
        let key = Coord::parse(&l.name)
            .map(|c| c.key())
            .unwrap_or_else(|| l.name.clone());
        // natives entries of the same artifact are distinct from the main artifact
        let key = if l.natives.is_some() {
            format!("{key}#natives")
        } else {
            key
        };
        if seen.insert(key) {
            libraries.push(l.clone());
        }
    }
    let arguments = match (&parent.arguments, &child.arguments) {
        (None, None) => None,
        (p, c) => {
            let p = p.clone().unwrap_or_default();
            let c = c.clone().unwrap_or_default();
            Some(Arguments {
                game: p.game.into_iter().chain(c.game).collect(),
                jvm: p.jvm.into_iter().chain(c.jvm).collect(),
                default_user_jvm: if c.default_user_jvm.is_empty() {
                    p.default_user_jvm
                } else {
                    c.default_user_jvm
                },
            })
        }
    };
    VersionJson {
        id: child.id.clone(),
        inherits_from: None,
        kind: child.kind.clone().or_else(|| parent.kind.clone()),
        main_class: child
            .main_class
            .clone()
            .or_else(|| parent.main_class.clone()),
        minecraft_arguments: child
            .minecraft_arguments
            .clone()
            .or_else(|| parent.minecraft_arguments.clone()),
        arguments,
        libraries,
        asset_index: child
            .asset_index
            .clone()
            .or_else(|| parent.asset_index.clone()),
        assets: child.assets.clone().or_else(|| parent.assets.clone()),
        downloads: child.downloads.clone().or_else(|| parent.downloads.clone()),
        java_version: child
            .java_version
            .clone()
            .or_else(|| parent.java_version.clone()),
        logging: match &child.logging {
            Some(l) if l.client.is_some() => Some(l.clone()),
            _ => parent.logging.clone(),
        },
        release_time: parent
            .release_time
            .clone()
            .or_else(|| child.release_time.clone()),
    }
}

/// Java major required by a version, from metadata, falling back to known history
/// for very old JSONs without `javaVersion`.
pub fn required_java(v: &VersionJson, mc_version: &str) -> u32 {
    if let Some(j) = &v.java_version {
        return j.major_version;
    }
    fallback_java_for(mc_version)
}

pub fn fallback_java_for(mc: &str) -> u32 {
    use std::cmp::Ordering::*;
    let c = |x: &str| cmp_dotted(mc, x);
    if !mc.starts_with("1.") {
        return 25; // year-based versions (26.x+)
    }
    if c("1.20.5") != Less {
        21
    } else if c("1.18") != Less {
        17
    } else if c("1.17") != Less {
        16
    } else {
        8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(os: &str, arch: &str, ver: &str) -> Env {
        Env {
            os: os.into(),
            os_version: ver.into(),
            arch: arch.into(),
            features: HashMap::new(),
        }
    }

    #[test]
    fn maven_coordinates() {
        assert_eq!(
            maven_path("org.ow2.asm:asm:9.7").unwrap(),
            "org/ow2/asm/asm/9.7/asm-9.7.jar"
        );
        assert_eq!(
            maven_path("org.lwjgl:lwjgl:3.4.3:natives-windows").unwrap(),
            "org/lwjgl/lwjgl/3.4.3/lwjgl-3.4.3-natives-windows.jar"
        );
        assert_eq!(
            maven_path("net.minecraft:client:1.21.1:mappings@tsrg").unwrap(),
            "net/minecraft/client/1.21.1/client-1.21.1-mappings.tsrg"
        );
        assert!(maven_path("bad").is_none());
    }

    #[test]
    fn rules_os_arch_and_version_range() {
        let win = env("windows", "x86_64", "10.0.26200");
        let old = env("windows", "x86_64", "10.0.10240");
        let r: Vec<Rule> = serde_json::from_str(
            r#"[{"action":"allow","os":{"name":"osx"}},{"action":"allow","os":{"name":"windows","versionRange":{"min":"10.0.17134"}}}]"#,
        )
        .unwrap();
        assert!(rules_allow(Some(&r), &win));
        assert!(!rules_allow(Some(&r), &old));
        let r: Vec<Rule> = serde_json::from_str(
            r#"[{"action":"allow"},{"action":"disallow","os":{"name":"osx"}}]"#,
        )
        .unwrap();
        assert!(rules_allow(Some(&r), &win));
        assert!(!rules_allow(Some(&r), &env("osx", "aarch64", "24.0")));
        let r: Vec<Rule> =
            serde_json::from_str(r#"[{"action":"allow","os":{"arch":"x86"}}]"#).unwrap();
        assert!(!rules_allow(Some(&r), &win));
        assert!(rules_allow(Some(&r), &env("windows", "x86", "10.0")));
        assert!(rules_allow(None, &win));
    }

    #[test]
    fn feature_rules() {
        let mut e = env("linux", "x86_64", "6.1");
        let args: Vec<Argument> = serde_json::from_str(
            r#"["--a",{"rules":[{"action":"allow","features":{"has_custom_resolution":true}}],"value":["--width","${resolution_width}"]},{"rules":[{"action":"allow","features":{"is_demo_user":true}}],"value":"--demo"}]"#,
        )
        .unwrap();
        assert_eq!(flatten_args(&args, &e), vec!["--a"]);
        e.features.insert("has_custom_resolution".into(), true);
        assert_eq!(
            flatten_args(&args, &e),
            vec!["--a", "--width", "${resolution_width}"]
        );
    }

    #[test]
    fn legacy_natives_resolution() {
        let lib: Library = serde_json::from_str(
            r#"{"name":"org.lwjgl.lwjgl:lwjgl-platform:2.9.4","natives":{"windows":"natives-windows-${arch}","linux":"natives-linux"},
            "extract":{"exclude":["META-INF/"]},
            "downloads":{"classifiers":{"natives-windows-64":{"path":"p/w64.jar","url":"https://x/w64.jar","sha1":"aa","size":3},"natives-linux":{"path":"p/l.jar","url":"https://x/l.jar","sha1":"bb","size":4}}}}"#,
        )
        .unwrap();
        let r = resolve_library(&lib, &env("windows", "x86_64", "10.0"));
        assert_eq!(r.len(), 1);
        assert!(r[0].is_native);
        assert_eq!(r[0].path, "p/w64.jar");
        assert_eq!(r[0].extract_exclude, vec!["META-INF/"]);
        assert!(resolve_library(&lib, &env("osx", "x86_64", "13")).is_empty());
    }

    #[test]
    fn fabric_style_library_uses_maven_base() {
        let lib: Library = serde_json::from_str(
            r#"{"name":"net.fabricmc:fabric-loader:0.16.0","url":"https://maven.fabricmc.net/"}"#,
        )
        .unwrap();
        let r = resolve_library(&lib, &env("windows", "x86_64", "10.0"));
        assert_eq!(
            r[0].url,
            "https://maven.fabricmc.net/net/fabricmc/fabric-loader/0.16.0/fabric-loader-0.16.0.jar"
        );
        assert!(!r[0].is_native);
    }

    #[test]
    fn merge_inheritance() {
        let parent: VersionJson = serde_json::from_str(
            r#"{"id":"1.21.1","mainClass":"net.minecraft.client.main.Main","assets":"17",
            "assetIndex":{"id":"17","url":"u"},"javaVersion":{"component":"java-runtime-delta","majorVersion":21},
            "arguments":{"game":["--username","${auth_player_name}"],"jvm":["-cp","${classpath}"]},
            "libraries":[{"name":"org.ow2.asm:asm:9.6"},{"name":"com.google:gson:2.10"}],
            "downloads":{"client":{"url":"https://x/client.jar","sha1":"aa","size":1}}}"#,
        )
        .unwrap();
        let child: VersionJson = serde_json::from_str(
            r#"{"id":"fabric-loader-0.16-1.21.1","inheritsFrom":"1.21.1","mainClass":"net.fabricmc.loader.impl.launch.knot.KnotClient",
            "arguments":{"game":[],"jvm":["-DFabricMcEmu= net.minecraft.client.main.Main "]},
            "libraries":[{"name":"org.ow2.asm:asm:9.7","url":"https://maven.fabricmc.net/"}]}"#,
        )
        .unwrap();
        let m = merge(&child, &parent);
        assert_eq!(m.id, "fabric-loader-0.16-1.21.1");
        assert_eq!(
            m.main_class.as_deref(),
            Some("net.fabricmc.loader.impl.launch.knot.KnotClient")
        );
        assert_eq!(m.libraries.len(), 2, "child asm overrides parent asm");
        assert_eq!(m.libraries[0].name, "org.ow2.asm:asm:9.7");
        assert_eq!(m.java_version.unwrap().major_version, 21);
        assert_eq!(m.arguments.as_ref().unwrap().jvm.len(), 3);
        assert!(m.downloads.unwrap().contains_key("client"));
    }

    #[test]
    fn java_fallbacks() {
        assert_eq!(fallback_java_for("1.12.2"), 8);
        assert_eq!(fallback_java_for("1.17.1"), 16);
        assert_eq!(fallback_java_for("1.20.4"), 17);
        assert_eq!(fallback_java_for("1.20.5"), 21);
        assert_eq!(fallback_java_for("26.3"), 25);
    }

    #[test]
    fn parses_real_version_shapes() {
        // Trimmed copy of the 26.3 JSON's argument section (default-user-jvm + versionRange).
        let v: VersionJson = serde_json::from_str(
            r#"{"id":"26.3","arguments":{"default-user-jvm":[{"value":["-Xms2G","-Xmx4G"]},
            {"rules":[{"action":"allow","os":{"name":"windows","versionRange":{"min":"10.0.17134"}}}],"value":["-XX:+UseZGC"]}],
            "game":["--version","${version_name}"],"jvm":["-cp","${classpath}"]},"libraries":[],"logging":{}}"#,
        )
        .unwrap();
        let a = v.arguments.unwrap();
        assert_eq!(
            flatten_args(&a.default_user_jvm, &env("windows", "x86_64", "10.0.26200")),
            vec!["-Xms2G", "-Xmx4G", "-XX:+UseZGC"]
        );
        assert!(v.logging.unwrap().client.is_none());
    }
}
