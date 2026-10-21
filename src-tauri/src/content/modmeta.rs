//! Mod metadata read from the jar itself (`fabric.mod.json`, `quilt.mod.json`,
//! `META-INF/mods.toml`, `META-INF/neoforge.mods.toml`), and checking of the
//! dependency version constraints mods declare. Platform metadata (Modrinth
//! dependencies) has no version ranges, so this is what catches cases like
//! "Iris 1.8.8 requires Sodium 0.6.x" before files reach the instance.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub enum DepKind {
    Required,
    Breaks,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dep {
    pub id: String,
    /// Alternatives (OR). Each alternative may contain several space-separated predicates (AND).
    pub ranges: Vec<String>,
    pub kind: DepKind,
    /// `fabric` predicates or `maven` version ranges
    pub syntax: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModMeta {
    pub id: String,
    pub name: String,
    pub version: String,
    pub deps: Vec<Dep>,
    pub provides: Vec<String>,
    /// File the metadata came from (outer jar name).
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Violation {
    pub mod_id: String,
    pub mod_name: String,
    pub file: String,
    pub dep_id: String,
    pub wanted: String,
    /// Installed version, if the dependency is present.
    pub found: Option<String>,
    /// `missing` | `version` | `breaks`
    pub kind: String,
}

impl Violation {
    pub fn describe(&self) -> String {
        match self.kind.as_str() {
            "missing" => format!(
                "{} 需要 {}（{}），但未安装",
                self.mod_name, self.dep_id, self.wanted
            ),
            "breaks" => format!(
                "{} 与 {} {} 不兼容（声明为冲突）",
                self.mod_name,
                self.dep_id,
                self.found.clone().unwrap_or_default()
            ),
            _ => format!(
                "{} 需要 {} {}，但安装的是 {}",
                self.mod_name,
                self.dep_id,
                self.wanted,
                self.found.clone().unwrap_or_default()
            ),
        }
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

fn read_zip_entry<R: Read + std::io::Seek>(
    z: &mut zip::ZipArchive<R>,
    name: &str,
) -> Option<Vec<u8>> {
    let mut e = z.by_name(name).ok()?;
    if e.size() > 16 * 1024 * 1024 {
        return None;
    }
    let mut v = Vec::new();
    e.read_to_end(&mut v).ok()?;
    Some(v)
}

fn dep_entries(v: Option<&serde_json::Value>, kind: DepKind) -> Vec<Dep> {
    let Some(obj) = v.and_then(|x| x.as_object()) else {
        return vec![];
    };
    obj.iter()
        .map(|(id, r)| Dep {
            id: id.clone(),
            ranges: match r {
                serde_json::Value::String(s) => vec![s.clone()],
                serde_json::Value::Array(a) => a
                    .iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect(),
                _ => vec!["*".into()],
            },
            kind: kind.clone(),
            syntax: "fabric",
        })
        .collect()
}

fn parse_fabric(bytes: &[u8], file: &str) -> Option<ModMeta> {
    // fabric.mod.json allows raw newlines in strings in practice; be lenient.
    let text = String::from_utf8_lossy(bytes).replace(['\r', '\n', '\t'], " ");
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(ModMeta {
        id: v.get("id")?.as_str()?.to_string(),
        name: v
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or_default()
            .to_string(),
        version: v
            .get("version")
            .and_then(|x| x.as_str())
            .unwrap_or("0")
            .to_string(),
        deps: [
            dep_entries(v.get("depends"), DepKind::Required),
            dep_entries(v.get("breaks"), DepKind::Breaks),
        ]
        .concat(),
        provides: v
            .get("provides")
            .and_then(|p| p.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default(),
        file: file.into(),
    })
}

fn manifest_version<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>) -> Option<String> {
    let mf = read_zip_entry(z, "META-INF/MANIFEST.MF")?;
    String::from_utf8_lossy(&mf).lines().find_map(|l| {
        l.strip_prefix("Implementation-Version:")
            .map(|s| s.trim().to_string())
    })
}

fn parse_mods_toml(bytes: &[u8], file: &str, jar_version: Option<String>) -> Vec<ModMeta> {
    let Ok(v) = toml::from_str::<toml::Value>(&String::from_utf8_lossy(bytes)) else {
        return vec![];
    };
    let mut out = Vec::new();
    let mods = v
        .get("mods")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();
    for m in mods {
        let Some(id) = m.get("modId").and_then(|x| x.as_str()) else {
            continue;
        };
        let mut version = m
            .get("version")
            .and_then(|x| x.as_str())
            .unwrap_or("0")
            .to_string();
        if version.contains("${") {
            version = jar_version.clone().unwrap_or_else(|| "0".into());
        }
        let deps = v
            .get("dependencies")
            .and_then(|d| d.get(id))
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|d| {
                        let dep_id = d.get("modId")?.as_str()?.to_string();
                        let side = d.get("side").and_then(|x| x.as_str()).unwrap_or("BOTH");
                        if side == "SERVER" {
                            return None;
                        }
                        let ty = d
                            .get("type")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_lowercase());
                        let mandatory = d.get("mandatory").and_then(|x| x.as_bool());
                        let kind = match (ty.as_deref(), mandatory) {
                            (Some("required"), _) | (None, Some(true)) => DepKind::Required,
                            (Some("incompatible"), _) => DepKind::Breaks,
                            _ => return None,
                        };
                        let range = d
                            .get("versionRange")
                            .and_then(|x| x.as_str())
                            .unwrap_or("")
                            .to_string();
                        Some(Dep {
                            id: dep_id,
                            ranges: vec![range],
                            kind,
                            syntax: "maven",
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.push(ModMeta {
            id: id.into(),
            name: m
                .get("displayName")
                .and_then(|x| x.as_str())
                .unwrap_or(id)
                .to_string(),
            version,
            deps,
            provides: vec![],
            file: file.into(),
        });
    }
    out
}

fn read_archive<R: Read + std::io::Seek>(
    z: &mut zip::ZipArchive<R>,
    file: &str,
    depth: u32,
) -> Vec<ModMeta> {
    let mut out = Vec::new();
    if let Some(b) = read_zip_entry(z, "fabric.mod.json")
        && let Some(m) = parse_fabric(&b, file)
    {
        out.push(m);
    }
    for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(b) = read_zip_entry(z, name) {
            let jv = manifest_version(z);
            out.extend(parse_mods_toml(&b, file, jv));
            break;
        }
    }
    // jar-in-jar (Fabric META-INF/jars, Forge META-INF/jarjar): bundled mods provide ids
    if depth == 0 {
        let nested: Vec<String> = z
            .file_names()
            .filter_map(|n| n.ok().map(String::from))
            .filter(|n| {
                (n.starts_with("META-INF/jars/") || n.starts_with("META-INF/jarjar/"))
                    && n.ends_with(".jar")
            })
            .collect();
        for n in nested {
            if let Some(b) = read_zip_entry(z, &n)
                && let Ok(mut inner) = zip::ZipArchive::new(std::io::Cursor::new(b))
            {
                out.extend(read_archive(&mut inner, file, 1));
            }
        }
    }
    out
}

/// All mod metadata in a jar (outer mod first, then bundled ones).
pub fn read_jar(path: &Path) -> Vec<ModMeta> {
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_default();
    let Ok(f) = std::fs::File::open(path) else {
        return vec![];
    };
    let Ok(mut z) = zip::ZipArchive::new(std::io::BufReader::new(f)) else {
        return vec![];
    };
    read_archive(&mut z, &file, 0)
}

// ---------------------------------------------------------------------------
// Versions & predicates
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct SemVer {
    pub core: Vec<u64>,
    pub pre: Option<String>,
}

pub fn parse_version(s: &str) -> SemVer {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split('+').next().unwrap_or(s);
    let (core, pre) = match s.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string())),
        None => (s, None),
    };
    let core = core
        .split('.')
        .map(|x| {
            x.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
                .parse()
                .unwrap_or(0)
        })
        .collect();
    SemVer { core, pre }
}

pub fn cmp(a: &SemVer, b: &SemVer) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let n = a.core.len().max(b.core.len());
    for i in 0..n {
        let (x, y) = (
            a.core.get(i).copied().unwrap_or(0),
            b.core.get(i).copied().unwrap_or(0),
        );
        if x != y {
            return x.cmp(&y);
        }
    }
    match (&a.pre, &b.pre) {
        (None, None) => Equal,
        (Some(_), None) => Less,
        (None, Some(_)) => Greater,
        (Some(x), Some(y)) => x.cmp(y),
    }
}

/// One Fabric predicate term, e.g. `>=1.2`, `0.6.x`, `~1.21`, `^2.0`, `*`, `1.20.1`.
fn fabric_term(term: &str, v: &SemVer) -> bool {
    let t = term.trim();
    if t.is_empty() || t == "*" {
        return true;
    }
    let (op, rest) = ["<=", ">=", "<", ">", "=", "~", "^"]
        .iter()
        .find_map(|op| t.strip_prefix(op).map(|r| (*op, r.trim())))
        .unwrap_or(("", t));
    // wildcard: 0.6.x / 1.x / 1.21.*
    if rest
        .split(['.', '-', '+'])
        .any(|p| p == "x" || p == "X" || p == "*")
    {
        let parts: Vec<&str> = rest.split('.').collect();
        let fixed: Vec<u64> = parts
            .iter()
            .take_while(|p| !matches!(**p, "x" | "X" | "*"))
            .map(|p| p.parse().unwrap_or(0))
            .collect();
        return v.core.iter().take(fixed.len()).copied().collect::<Vec<_>>() == fixed;
    }
    let target = parse_version(rest);
    use std::cmp::Ordering::*;
    let c = cmp(v, &target);
    match op {
        ">=" => c != Less,
        "<=" => c != Greater,
        ">" => c == Greater,
        "<" => c == Less,
        "~" => {
            c != Less
                && v.core.first() == target.core.first()
                && v.core.get(1).unwrap_or(&0) == target.core.get(1).unwrap_or(&0)
        }
        "^" => c != Less && v.core.first() == target.core.first(),
        _ => {
            // exact; versions with fewer components match as prefix ("1.21" == "1.21.0")
            c == Equal
        }
    }
}

/// Maven version range, e.g. `[0.6,0.7)`, `[1.20.1]`, `[47,)`, or a bare soft requirement.
fn maven_range(r: &str, v: &SemVer) -> bool {
    let r = r.trim();
    if r.is_empty() || r == "*" {
        return true;
    }
    // unions: [1,2),[3,4)
    let mut parts = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    for c in r.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    parts.push(cur);
    parts.iter().any(|p| maven_single(p.trim(), v))
}

fn maven_single(r: &str, v: &SemVer) -> bool {
    if !(r.starts_with('[') || r.starts_with('(')) {
        // bare version = soft requirement ("at least" semantics in practice)
        return cmp(v, &parse_version(r)) != std::cmp::Ordering::Less;
    }
    let inc_lo = r.starts_with('[');
    let inc_hi = r.ends_with(']');
    let inner = &r[1..r.len().saturating_sub(1)];
    use std::cmp::Ordering::*;
    match inner.split_once(',') {
        None => cmp(v, &parse_version(inner)) == Equal,
        Some((lo, hi)) => {
            let ok_lo = lo.trim().is_empty() || {
                let c = cmp(v, &parse_version(lo));
                c == Greater || (inc_lo && c == Equal)
            };
            let ok_hi = hi.trim().is_empty() || {
                let c = cmp(v, &parse_version(hi));
                c == Less || (inc_hi && c == Equal)
            };
            ok_lo && ok_hi
        }
    }
}

pub fn satisfies(dep: &Dep, version: &str) -> bool {
    let v = parse_version(version);
    match dep.syntax {
        "maven" => dep.ranges.iter().any(|r| maven_range(r, &v)),
        _ => dep
            .ranges
            .iter()
            .any(|alt| alt.split_whitespace().all(|t| fabric_term(t, &v)) || alt.trim().is_empty()),
    }
}

/// Environment-provided ids (game, loader, java).
pub struct Builtins {
    pub minecraft: String,
    pub loader: String,
    pub loader_version: String,
    pub java_major: u32,
}

fn builtin_version(id: &str, b: &Builtins) -> Option<Option<String>> {
    match id {
        "minecraft" => Some(Some(b.minecraft.clone())),
        "java" if b.java_major == 0 => Some(None),
        "java" => Some(Some(b.java_major.to_string())),
        "fabricloader" | "fabric-loader" if b.loader == "fabric" => {
            Some(Some(b.loader_version.clone()))
        }
        "forge" if b.loader == "forge" => Some(Some(b.loader_version.clone())),
        "neoforge" if b.loader == "neoforge" => Some(Some(b.loader_version.clone())),
        // platform/internal ids we cannot version-check reliably
        "fabricloader" | "fabric-loader" | "forge" | "neoforge" | "fml" | "javafml"
        | "mixinextras" | "quilt_loader" => Some(None),
        _ => None,
    }
}

/// Check declared dependency constraints across a set of mods.
pub fn check(mods: &[ModMeta], b: &Builtins) -> Vec<Violation> {
    let mut present: HashMap<String, String> = HashMap::new();
    for m in mods {
        present.entry(m.id.clone()).or_insert(m.version.clone());
        for p in &m.provides {
            present.entry(p.clone()).or_insert(m.version.clone());
        }
    }
    let mut out = Vec::new();
    // Only top-level mods' constraints are reported; bundled mods are the author's responsibility.
    let mut seen_files = std::collections::HashSet::new();
    for m in mods {
        if !seen_files.insert((m.file.clone(), m.id.clone())) {
            continue;
        }
        for d in &m.deps {
            let found = match builtin_version(&d.id, b) {
                Some(Some(v)) => Some(v),
                Some(None) => continue,
                None => present.get(&d.id).cloned(),
            };
            let name = if m.name.is_empty() {
                m.id.clone()
            } else {
                m.name.clone()
            };
            match (&d.kind, &found) {
                (DepKind::Required, None) => out.push(Violation {
                    mod_id: m.id.clone(),
                    mod_name: name,
                    file: m.file.clone(),
                    dep_id: d.id.clone(),
                    wanted: d.ranges.join(" 或 "),
                    found: None,
                    kind: "missing".into(),
                }),
                (DepKind::Required, Some(v)) if !satisfies(d, v) => out.push(Violation {
                    mod_id: m.id.clone(),
                    mod_name: name,
                    file: m.file.clone(),
                    dep_id: d.id.clone(),
                    wanted: d.ranges.join(" 或 "),
                    found: Some(v.clone()),
                    kind: "version".into(),
                }),
                (DepKind::Breaks, Some(v)) if satisfies(d, v) => out.push(Violation {
                    mod_id: m.id.clone(),
                    mod_name: name,
                    file: m.file.clone(),
                    dep_id: d.id.clone(),
                    wanted: d.ranges.join(" 或 "),
                    found: Some(v.clone()),
                    kind: "breaks".into(),
                }),
                _ => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dep(r: &str) -> Dep {
        Dep {
            id: "x".into(),
            ranges: vec![r.into()],
            kind: DepKind::Required,
            syntax: "fabric",
        }
    }
    fn mdep(r: &str) -> Dep {
        Dep {
            id: "x".into(),
            ranges: vec![r.into()],
            kind: DepKind::Required,
            syntax: "maven",
        }
    }

    #[test]
    fn fabric_predicates() {
        assert!(satisfies(&dep("0.6.x"), "0.6.13+mc1.21.1"));
        assert!(!satisfies(&dep("0.6.x"), "0.8.13+mc1.21.1"));
        assert!(satisfies(&dep(">=1.8.13"), "1.8.13"));
        assert!(satisfies(&dep(">=0.16 <0.17"), "0.16.9"));
        assert!(!satisfies(&dep(">=0.16 <0.17"), "0.17.0"));
        assert!(satisfies(&dep("~1.21"), "1.21.1"));
        assert!(!satisfies(&dep("~1.21"), "1.22"));
        assert!(satisfies(&dep("^2.1"), "2.9"));
        assert!(satisfies(&dep("*"), "anything"));
        assert!(satisfies(&dep("1.21.1"), "1.21.1"));
        let alt = Dep {
            id: "x".into(),
            ranges: vec!["1.20.1".into(), "1.21.x".into()],
            kind: DepKind::Required,
            syntax: "fabric",
        };
        assert!(satisfies(&alt, "1.21.4"));
    }

    #[test]
    fn maven_ranges() {
        assert!(satisfies(&mdep("[0.6,0.7)"), "0.6.5"));
        assert!(!satisfies(&mdep("[0.6,0.7)"), "0.7"));
        assert!(satisfies(&mdep("[1.20.1]"), "1.20.1"));
        assert!(satisfies(&mdep("[47,)"), "47.2.0"));
        assert!(!satisfies(&mdep("(,1.20)"), "1.20"));
        assert!(satisfies(&mdep("[1,2),[3,4)"), "3.5"));
        assert!(satisfies(&mdep(""), "1"));
    }

    #[test]
    fn iris_sodium_conflict_is_detected() {
        let iris = ModMeta {
            id: "iris".into(),
            name: "Iris".into(),
            version: "1.8.8+mc1.21.1".into(),
            deps: vec![
                Dep {
                    id: "sodium".into(),
                    ranges: vec!["0.6.x".into()],
                    kind: DepKind::Required,
                    syntax: "fabric",
                },
                Dep {
                    id: "minecraft".into(),
                    ranges: vec!["1.21.1".into()],
                    kind: DepKind::Required,
                    syntax: "fabric",
                },
            ],
            provides: vec![],
            file: "iris.jar".into(),
        };
        let sodium = ModMeta {
            id: "sodium".into(),
            name: "Sodium".into(),
            version: "0.8.13+mc1.21.1".into(),
            deps: vec![Dep {
                id: "iris".into(),
                ranges: vec!["<1.8.13".into()],
                kind: DepKind::Breaks,
                syntax: "fabric",
            }],
            provides: vec![],
            file: "sodium.jar".into(),
        };
        let b = Builtins {
            minecraft: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: "0.19.5".into(),
            java_major: 21,
        };
        let v = check(&[iris.clone(), sodium], &b);
        assert_eq!(v.len(), 2);
        assert!(
            v.iter()
                .any(|x| x.kind == "version" && x.dep_id == "sodium")
        );
        assert!(v.iter().any(|x| x.kind == "breaks" && x.dep_id == "iris"));
        let ok_sodium = ModMeta {
            version: "0.6.13+mc1.21.1".into(),
            deps: vec![],
            id: "sodium".into(),
            name: "Sodium".into(),
            provides: vec![],
            file: "s.jar".into(),
        };
        assert!(check(&[iris, ok_sodium], &b).is_empty());
    }

    #[test]
    fn parses_fabric_and_mods_toml() {
        let m = parse_fabric(br#"{"schemaVersion":1,"id":"modmenu","version":"11.0.5","name":"Mod Menu","depends":{"fabric-api-base":"*","minecraft":[">=1.21"]},"breaks":{"x":"<1"},"provides":["mm"]}"#, "a.jar").unwrap();
        assert_eq!(m.id, "modmenu");
        assert_eq!(m.deps.len(), 3);
        assert_eq!(m.provides, vec!["mm"]);
        let t = br#"
modLoader="javafml"
[[mods]]
modId="examplemod"
version="${file.jarVersion}"
displayName="Example"
[[dependencies.examplemod]]
modId="neoforge"
type="required"
versionRange="[21.1,)"
side="BOTH"
[[dependencies.examplemod]]
modId="jei"
type="optional"
versionRange="[19,)"
"#;
        let ms = parse_mods_toml(t, "e.jar", Some("1.2.3".into()));
        assert_eq!(ms[0].version, "1.2.3");
        assert_eq!(ms[0].deps.len(), 1);
        assert_eq!(ms[0].deps[0].syntax, "maven");
    }
}
