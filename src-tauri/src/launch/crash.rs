//! Evidence-based crash diagnosis. Every finding quotes the line that triggered it;
//! nothing is reported without a matching pattern, and confidence is stated.

use regex::Regex;
use serde::Serialize;
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: String,
    pub title: String,
    pub suggestion: String,
    /// The log line(s) that matched.
    pub evidence: String,
    /// `high` = the pattern names the cause directly; `medium` = likely cause.
    pub confidence: String,
}

struct Rule {
    id: &'static str,
    re: Regex,
    title: &'static str,
    suggestion: &'static str,
    confidence: &'static str,
}

fn rules() -> &'static Vec<Rule> {
    static R: OnceLock<Vec<Rule>> = OnceLock::new();
    R.get_or_init(|| {
        let r = |id, re: &str, title, suggestion, confidence| Rule { id, re: Regex::new(re).expect("crash regex"), title, suggestion, confidence };
        vec![
            r("oom", r"java\.lang\.OutOfMemoryError", "Java 内存不足", "在实例的“Java 与内存”中适当提高最大内存；整合包通常需要 4–8 GB。", "high"),
            r("heap_reserve", r"Could not reserve enough space for (?:object heap|\d+KB object heap)", "无法分配所设置的内存", "最大内存超过了可用内存或 32 位 Java 的上限。请降低最大内存，或改用 64 位 Java。", "high"),
            r("class_version", r"(?:UnsupportedClassVersionError|Unsupported class file major version|has been compiled by a more recent version of the Java Runtime \(class file version (\d+))", "Java 版本过低", "某个模组或游戏本体需要更新的 Java。请在实例设置中改为自动选择 Java，或选择更高版本的 Java。", "high"),
            r("urlclassloader", r"ClassLoaders\$AppClassLoader cannot be cast to (?:class )?java\.net\.URLClassLoader", "需要 Java 8", "该版本的 Forge / LaunchWrapper 只能在 Java 8 上运行，请为该实例选择 Java 8。", "high"),
            r("fabric_deps", r"(?:Incompatible mods? found!|Mod resolution encountered an incompatible mod set|requires (?:any version|version [^ ]+) of (?:mod )?'?[\w-]+'?, which is missing)", "Fabric 模组依赖缺失或不兼容", "查看证据中提到的模组，使用“修复依赖”安装缺失的前置，或移除不兼容的模组。", "high"),
            r("forge_deps", r"(?:Missing or unsupported mandatory dependencies|Mod \S+ requires \S+|ModLoadingException.*requires)", "Forge/NeoForge 模组依赖缺失", "安装证据中列出的前置模组，或检查模组是否与当前加载器版本匹配。", "high"),
            r("duplicate_mods", r"(?:DuplicateModsFoundException|Found duplicate mods|Duplicate mods found|duplicate mod ID)", "存在重复的模组", "mods 文件夹中有同一模组的多个版本，请保留一个。", "high"),
            r("mixin", r"(?:Mixin apply(?: for mod \S+)? failed|MixinApplyError|InvalidMixinException|Mixin transformation of \S+ failed)", "模组之间发生 Mixin 冲突", "证据中提到的模组与其他模组或当前版本不兼容。尝试更新或逐个禁用相关模组排查。", "medium"),
            r("wrong_loader", r"(?:This mod is for Forge|requires Fabric Loader|is a Fabric mod and cannot be loaded|NeoForge mod .* on Forge)", "模组与加载器不匹配", "该模组不是为当前加载器制作的，请卸载并安装对应加载器的版本。", "high"),
            r("gl_driver", r"(?:Pixel format not accelerated|GLFW error 65542|WGL: The driver does not appear to support OpenGL|Failed to create (?:OpenGL|GL) context|No OpenGL context)", "显卡驱动不支持所需的 OpenGL", "请更新显卡驱动；笔记本请确保游戏使用独立显卡。", "high"),
            r("exit_access_violation", r"EXCEPTION_ACCESS_VIOLATION", "原生代码崩溃（访问冲突）", "通常与显卡驱动、光影或原生库有关。请更新显卡驱动，并尝试移除光影或渲染类模组。", "medium"),
            r("optifine_conflict", r"(?:OptiFine.*(?:incompatible|not compatible)|NoSuchMethodError: .*optifine)", "OptiFine 与其他模组冲突", "OptiFine 与许多模组（如 Sodium、部分 Forge 模组）不兼容，请移除 OptiFine 或冲突模组。", "medium"),
            r("corrupt_jar", r"(?:java\.util\.zip\.ZipException|ZipException: (?:invalid|zip END header not found)|error in opening zip file)", "文件损坏", "有 jar 文件损坏或下载不完整。请使用“修复”重新校验游戏文件，并检查最近安装的模组。", "high"),
            r("port_or_session", r"(?:Invalid session|Failed to login: Invalid session)", "登录会话无效", "请在账户页刷新或重新登录 Microsoft 账户。", "high"),
        ]
    })
}

/// Analyse log/crash text and return findings (deduplicated by rule).
pub fn analyze(text: &str) -> Vec<Finding> {
    let mut out: Vec<Finding> = Vec::new();
    for rule in rules() {
        let mut evidence: Vec<String> = Vec::new();
        for line in text.lines() {
            if rule.re.is_match(line) {
                let l = line.trim();
                let l: String = l.chars().take(300).collect();
                if !evidence.contains(&l) {
                    evidence.push(l);
                }
                if evidence.len() >= 3 {
                    break;
                }
            }
        }
        if !evidence.is_empty() {
            let mut title = rule.title.to_string();
            if rule.id == "class_version" {
                static VER: OnceLock<Regex> = OnceLock::new();
                #[allow(clippy::regex_creation_in_loops)] // compiled once via OnceLock
                let ver =
                    VER.get_or_init(|| Regex::new(r"class file version (\d+)").expect("regex"));
                if let Some(c) = ver
                    .captures(text)
                    .and_then(|c| c.get(1))
                    .and_then(|m| m.as_str().parse::<u32>().ok())
                {
                    title = format!("{}（需要 Java {}）", rule.title, c.saturating_sub(44));
                }
            }
            out.push(Finding {
                id: rule.id.into(),
                title,
                suggestion: rule.suggestion.into(),
                evidence: crate::redact::redact(&evidence.join("\n")),
                confidence: rule.confidence.into(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_known_causes_with_evidence() {
        let log = "[12:00:00] [main/INFO]: Loading\nException in thread \"main\" java.lang.OutOfMemoryError: Java heap space\n";
        let f = analyze(log);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].id, "oom");
        assert!(f[0].evidence.contains("OutOfMemoryError"));

        let log = "java.lang.UnsupportedClassVersionError: x has been compiled by a more recent version of the Java Runtime (class file version 65.0)";
        let f = analyze(log);
        assert_eq!(f[0].id, "class_version");
        assert!(f[0].title.contains("Java 21"), "{}", f[0].title);

        let log = "java.lang.ClassCastException: class jdk.internal.loader.ClassLoaders$AppClassLoader cannot be cast to class java.net.URLClassLoader";
        assert_eq!(analyze(log)[0].id, "urlclassloader");
    }

    #[test]
    fn no_findings_without_evidence() {
        assert!(analyze("[Render thread/INFO]: Stopping!\n").is_empty());
    }

    #[test]
    fn fabric_missing_dependency() {
        let log = "net.fabricmc.loader.impl.FormattedException: Mod resolution encountered an incompatible mod set!\n - Mod 'Sodium' (sodium) requires any version of 'fabric-api', which is missing!";
        let ids: Vec<String> = analyze(log).into_iter().map(|f| f.id).collect();
        assert!(ids.contains(&"fabric_deps".to_string()));
    }
}
