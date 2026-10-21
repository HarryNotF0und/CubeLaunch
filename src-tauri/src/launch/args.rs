//! Launch command construction. Produces a program + argument vector that is passed
//! directly to the OS process API (never through a shell), so paths with spaces,
//! Chinese characters or quotes need no escaping.

use crate::error::{AppError, AppResult};
use crate::meta::mojang::{Env, VersionJson, flatten_args, resolve_library};
use crate::paths::Paths;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct AuthInfo {
    pub name: String,
    /// UUID without dashes
    pub uuid: String,
    pub access_token: String,
    pub xuid: String,
    /// `msa` | `legacy`
    pub user_type: String,
}

#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub version: VersionJson,
    pub paths: Paths,
    pub instance_dir_name: String,
    pub java_path: PathBuf,
    pub auth: AuthInfo,
    pub max_mb: u32,
    pub min_mb: Option<u32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fullscreen: bool,
    /// User JVM args; when empty the version's `default-user-jvm` set is used.
    pub jvm_args: Vec<String>,
    pub game_args: Vec<String>,
    pub join_server: Option<String>,
    pub env: Env,
}

#[derive(Debug, Clone)]
pub struct LaunchCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub classpath: Vec<PathBuf>,
    /// Legacy natives jars to extract into the natives dir: (jar, exclude prefixes).
    pub natives: Vec<(PathBuf, Vec<String>)>,
    pub natives_dir: PathBuf,
    pub logging_config: Option<PathBuf>,
}

pub const LAUNCHER_NAME: &str = "CubeLaunch";

/// Shell-like splitting of user-entered argument strings. Supports single and
/// double quotes; does not expand variables.
pub fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if c == '\\' && q == '"' && chars.peek() == Some(&'"') {
                    cur.push(chars.next().unwrap_or('"'));
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                    in_token = true;
                } else if c.is_whitespace() {
                    if in_token {
                        out.push(std::mem::take(&mut cur));
                        in_token = false;
                    }
                } else {
                    cur.push(c);
                    in_token = true;
                }
            }
        }
    }
    if quote.is_some() {
        return Err("参数中的引号没有闭合".into());
    }
    if in_token {
        out.push(cur);
    }
    Ok(out)
}

fn substitute(arg: &str, vars: &HashMap<&str, String>) -> String {
    if !arg.contains("${") {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len());
    let mut rest = arg;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find('}') {
            Some(end) => {
                let key = &after[..end];
                match vars.get(key) {
                    Some(v) => out.push_str(v),
                    None => {
                        out.push_str("${");
                        out.push_str(key);
                        out.push('}');
                    }
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

fn has_arg_var(v: &VersionJson, var: &str) -> bool {
    let needle = format!("${{{var}}}");
    if let Some(a) = &v.arguments {
        let s = serde_json::to_string(&a.game).unwrap_or_default();
        if s.contains(&needle) {
            return true;
        }
    }
    v.minecraft_arguments
        .as_deref()
        .map(|m| m.contains(&needle))
        .unwrap_or(false)
}

pub fn build(spec: &LaunchSpec) -> AppResult<LaunchCommand> {
    let v = &spec.version;
    let paths = &spec.paths;
    let game_dir = paths.game_dir(&spec.instance_dir_name);
    let natives_dir = paths.natives_dir(&spec.instance_dir_name);
    let libs_dir = paths.libraries_dir();
    let main_class = v
        .main_class
        .clone()
        .ok_or_else(|| AppError::new("invalid_meta", "版本信息缺少主类（mainClass）"))?;

    // ---- classpath & natives
    let mut env = spec.env.clone();
    let custom_res = !spec.fullscreen && spec.width.is_some() && spec.height.is_some();
    env.features
        .insert("has_custom_resolution".into(), custom_res);
    env.features.insert("is_demo_user".into(), false);
    let quick_play = spec.join_server.is_some() && has_arg_var(v, "quickPlayMultiplayer");
    env.features.insert("has_quick_plays_support".into(), false);
    env.features
        .insert("is_quick_play_multiplayer".into(), quick_play);
    env.features
        .insert("is_quick_play_singleplayer".into(), false);
    env.features.insert("is_quick_play_realms".into(), false);

    let mut classpath: Vec<PathBuf> = Vec::new();
    let mut natives = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for lib in &v.libraries {
        for r in resolve_library(lib, &env) {
            let p = libs_dir.join(&r.path);
            if r.is_native {
                natives.push((p, r.extract_exclude.clone()));
            } else if seen.insert(p.clone()) {
                classpath.push(p);
            }
        }
    }
    let jar = paths.version_jar(&v.id);
    classpath.push(jar);
    let sep = if env.os == "windows" { ";" } else { ":" };
    let cp_string = classpath
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join(sep);

    // ---- assets
    let asset_id = v
        .asset_index
        .as_ref()
        .map(|a| a.id.clone())
        .or_else(|| v.assets.clone())
        .unwrap_or_else(|| "legacy".into());
    let assets_root = paths.assets_dir();
    let game_assets = if asset_id == "legacy" || asset_id == "pre-1.6" {
        if asset_id == "pre-1.6" {
            game_dir.join("resources")
        } else {
            assets_root.join("virtual").join("legacy")
        }
    } else {
        assets_root.clone()
    };

    let (host, port) = match &spec.join_server {
        Some(s) => split_server(s),
        None => (String::new(), String::new()),
    };
    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", spec.auth.name.clone());
    vars.insert("version_name", v.id.clone());
    vars.insert("game_directory", game_dir.to_string_lossy().to_string());
    vars.insert("assets_root", assets_root.to_string_lossy().to_string());
    vars.insert("game_assets", game_assets.to_string_lossy().to_string());
    vars.insert("assets_index_name", asset_id.clone());
    vars.insert("auth_uuid", spec.auth.uuid.clone());
    vars.insert("auth_access_token", spec.auth.access_token.clone());
    vars.insert(
        "auth_session",
        format!("token:{}:{}", spec.auth.access_token, spec.auth.uuid),
    );
    vars.insert("auth_xuid", spec.auth.xuid.clone());
    vars.insert("clientid", String::new());
    vars.insert("user_type", spec.auth.user_type.clone());
    vars.insert("user_properties", "{}".into());
    vars.insert(
        "version_type",
        v.kind.clone().unwrap_or_else(|| "release".into()),
    );
    vars.insert("resolution_width", spec.width.unwrap_or(854).to_string());
    vars.insert("resolution_height", spec.height.unwrap_or(480).to_string());
    vars.insert(
        "natives_directory",
        natives_dir.to_string_lossy().to_string(),
    );
    vars.insert("launcher_name", LAUNCHER_NAME.into());
    vars.insert("launcher_version", env!("CARGO_PKG_VERSION").into());
    vars.insert("classpath", cp_string);
    vars.insert("classpath_separator", sep.into());
    vars.insert("library_directory", libs_dir.to_string_lossy().to_string());
    vars.insert(
        "quickPlayMultiplayer",
        spec.join_server.clone().unwrap_or_default(),
    );
    vars.insert("quickPlayPath", String::new());

    let mut args: Vec<String> = Vec::new();
    // ---- memory first
    args.push(format!("-Xmx{}m", spec.max_mb));
    if let Some(min) = spec.min_mb {
        args.push(format!("-Xms{}m", min.min(spec.max_mb)));
    }
    // ---- console output as UTF-8 so logs with non-ASCII paths/names decode correctly
    //      (`stdout.encoding` for Java 18+, `sun.stdout.encoding` for older JVMs)
    for p in [
        "-Dstdout.encoding=UTF-8",
        "-Dstderr.encoding=UTF-8",
        "-Dsun.stdout.encoding=UTF-8",
        "-Dsun.stderr.encoding=UTF-8",
    ] {
        args.push(p.into());
    }
    // ---- user / default JVM args (version defaults minus heap flags we manage)
    if spec.jvm_args.is_empty() {
        if let Some(a) = &v.arguments {
            for x in flatten_args(&a.default_user_jvm, &env) {
                if !x.starts_with("-Xmx") && !x.starts_with("-Xms") {
                    args.push(x);
                }
            }
        }
    } else {
        args.extend(spec.jvm_args.iter().cloned());
    }
    // ---- version JVM args
    match &v.arguments {
        Some(a) if !a.jvm.is_empty() => {
            for x in flatten_args(&a.jvm, &env) {
                args.push(substitute(&x, &vars));
            }
        }
        _ => {
            if env.os == "windows" {
                args.push("-XX:HeapDumpPath=MojangTricksIntelDriversForPerformance_javaw.exe_minecraft.exe.heapdump".into());
            }
            if env.os == "osx" {
                args.push("-XstartOnFirstThread".into());
            }
            if env.arch == "x86" {
                args.push("-Xss1M".into());
            }
            args.push(substitute(
                "-Djava.library.path=${natives_directory}",
                &vars,
            ));
            args.push(format!("-Dminecraft.launcher.brand={LAUNCHER_NAME}"));
            args.push(format!(
                "-Dminecraft.launcher.version={}",
                env!("CARGO_PKG_VERSION")
            ));
            args.push("-cp".into());
            args.push(vars["classpath"].clone());
        }
    }
    // ---- logging config (Mojang's log4j config also carries the Log4Shell fix)
    let mut logging_config = None;
    if let Some(lc) = v.logging.as_ref().and_then(|l| l.client.as_ref())
        && let Some(id) = &lc.file.id
    {
        let p = paths.assets_dir().join("log_configs").join(id);
        let mut lv = vars.clone();
        lv.insert("path", p.to_string_lossy().to_string());
        args.push(substitute(&lc.argument, &lv));
        logging_config = Some(p);
    }
    args.push(main_class);
    // ---- game args
    match (&v.arguments, &v.minecraft_arguments) {
        (Some(a), _) if !a.game.is_empty() => {
            for x in flatten_args(&a.game, &env) {
                args.push(substitute(&x, &vars));
            }
        }
        (_, Some(m)) => {
            for x in m.split_whitespace() {
                args.push(substitute(x, &vars));
            }
        }
        _ => {}
    }
    // legacy versions without the resolution feature
    if custom_res && !has_arg_var(v, "resolution_width") {
        args.extend([
            "--width".into(),
            vars["resolution_width"].clone(),
            "--height".into(),
            vars["resolution_height"].clone(),
        ]);
    }
    if spec.fullscreen {
        args.push("--fullscreen".into());
    }
    if spec.join_server.is_some() && !quick_play {
        args.extend(["--server".into(), host, "--port".into(), port]);
    }
    args.extend(spec.game_args.iter().cloned());

    Ok(LaunchCommand {
        program: spec.java_path.clone(),
        args,
        cwd: game_dir,
        classpath,
        natives,
        natives_dir,
        logging_config,
    })
}

fn split_server(s: &str) -> (String, String) {
    let s = s.trim();
    // [ipv6]:port
    if let Some(rest) = s.strip_prefix('[')
        && let Some((h, p)) = rest.split_once("]:")
    {
        return (h.to_string(), p.to_string());
    }
    match s.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) && !h.contains(':') => {
            (h.to_string(), p.to_string())
        }
        _ => (s.to_string(), "25565".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(v: VersionJson, root: &str, dir: &str) -> LaunchSpec {
        LaunchSpec {
            version: v,
            paths: Paths::new(root),
            instance_dir_name: dir.into(),
            java_path: PathBuf::from("C:/Program Files/Java/bin/java.exe"),
            auth: AuthInfo {
                name: "Steve".into(),
                uuid: "0123456789abcdef0123456789abcdef".into(),
                access_token: "TOKEN".into(),
                xuid: "".into(),
                user_type: "legacy".into(),
            },
            max_mb: 4096,
            min_mb: Some(1024),
            width: Some(1280),
            height: Some(720),
            fullscreen: false,
            jvm_args: vec![],
            game_args: vec![],
            join_server: None,
            env: Env {
                os: "windows".into(),
                os_version: "10.0.26200".into(),
                arch: "x86_64".into(),
                features: Default::default(),
            },
        }
    }

    fn modern() -> VersionJson {
        serde_json::from_str(
            r#"{"id":"26.3","type":"release","mainClass":"net.minecraft.client.main.Main","assetIndex":{"id":"34","url":"u"},
            "arguments":{"default-user-jvm":[{"value":["-Xms2G","-Xmx4G","-XX:+UseCompactObjectHeaders"]}],
            "game":["--username","${auth_player_name}","--version","${version_name}","--gameDir","${game_directory}","--assetsDir","${assets_root}","--assetIndex","${assets_index_name}","--uuid","${auth_uuid}","--accessToken","${auth_access_token}",
              {"rules":[{"action":"allow","features":{"has_custom_resolution":true}}],"value":["--width","${resolution_width}","--height","${resolution_height}"]},
              {"rules":[{"action":"allow","features":{"is_quick_play_multiplayer":true}}],"value":["--quickPlayMultiplayer","${quickPlayMultiplayer}"]}],
            "jvm":["-Djava.library.path=${natives_directory}/java","-cp","${classpath}"]},
            "libraries":[{"name":"org.lwjgl:lwjgl:3.4.3","downloads":{"artifact":{"path":"org/lwjgl/lwjgl/3.4.3/lwjgl-3.4.3.jar","url":"u","sha1":"a","size":1}}},
              {"name":"org.lwjgl:lwjgl:3.4.3:natives-macos","rules":[{"action":"allow","os":{"name":"osx"}}],"downloads":{"artifact":{"path":"x/mac.jar","url":"u"}}}],
            "logging":{"client":{"argument":"-Dlog4j.configurationFile=${path}","file":{"id":"client-1.21.2.xml","url":"u"}}}}"#,
        )
        .unwrap()
    }

    fn idx(args: &[String], k: &str) -> usize {
        args.iter()
            .position(|a| a == k)
            .unwrap_or_else(|| panic!("missing {k} in {args:?}"))
    }

    #[test]
    fn modern_args_with_special_paths() {
        let s = spec(modern(), "D:/我的 游戏/Cube Launch", "生存 实例 #1");
        let c = build(&s).unwrap();
        let a = &c.args;
        assert_eq!(a[0], "-Xmx4096m");
        assert_eq!(a[1], "-Xms1024m");
        assert!(
            a.contains(&"-XX:+UseCompactObjectHeaders".to_string()),
            "default-user-jvm applied"
        );
        assert!(
            !a.iter().any(|x| x == "-Xmx4G" || x == "-Xms2G"),
            "version default heap flags dropped"
        );
        let gd = &a[idx(a, "--gameDir") + 1];
        assert!(
            gd.contains("生存 实例 #1") && gd.ends_with("minecraft"),
            "{gd}"
        );
        assert_eq!(a[idx(a, "--username") + 1], "Steve");
        assert_eq!(a[idx(a, "--width") + 1], "1280");
        assert!(
            !a.iter().any(|x| x.contains("${")),
            "all vars substituted: {a:?}"
        );
        // classpath: only platform libs, version jar last, ';' separated on windows
        let cp = &a[idx(a, "-cp") + 1];
        assert!(cp.contains("lwjgl-3.4.3.jar"));
        assert!(!cp.contains("mac.jar"));
        assert!(cp.ends_with("26.3.jar"));
        assert_eq!(cp.matches(';').count(), 1);
        // logging config before main class, main class before game args
        let main = idx(a, "net.minecraft.client.main.Main");
        assert!(
            a[..main]
                .iter()
                .any(|x| x.starts_with("-Dlog4j.configurationFile="))
        );
        assert!(idx(a, "--username") > main);
        assert!(!a.contains(&"--quickPlayMultiplayer".to_string()));
    }

    #[test]
    fn user_jvm_args_replace_defaults_and_quick_play() {
        let mut s = spec(modern(), "/root", "a");
        s.jvm_args = vec!["-XX:+UseG1GC".into()];
        s.join_server = Some("mc.example.com:25566".into());
        s.min_mb = None;
        let a = build(&s).unwrap().args;
        assert!(a.contains(&"-XX:+UseG1GC".to_string()));
        assert!(!a.contains(&"-XX:+UseCompactObjectHeaders".to_string()));
        assert!(!a.iter().any(|x| x.starts_with("-Xms")));
        assert_eq!(
            a[idx(&a, "--quickPlayMultiplayer") + 1],
            "mc.example.com:25566"
        );
    }

    #[test]
    fn legacy_minecraft_arguments() {
        let v: VersionJson = serde_json::from_str(
            r#"{"id":"1.7.10","mainClass":"net.minecraft.client.main.Main","assets":"1.7.10","assetIndex":{"id":"1.7.10","url":"u"},
            "minecraftArguments":"--username ${auth_player_name} --session ${auth_session} --gameDir ${game_directory} --assetsDir ${game_assets} --userProperties ${user_properties}",
            "libraries":[]}"#,
        )
        .unwrap();
        let mut s = spec(v, "/root", "old");
        s.join_server = Some("play.example.com".into());
        s.fullscreen = true;
        let c = build(&s).unwrap();
        let a = &c.args;
        assert!(a.iter().any(|x| x.starts_with("-Djava.library.path=")));
        assert_eq!(
            a[idx(a, "--session") + 1],
            "token:TOKEN:0123456789abcdef0123456789abcdef"
        );
        assert_eq!(a[idx(a, "--userProperties") + 1], "{}");
        assert_eq!(a[idx(a, "--server") + 1], "play.example.com");
        assert_eq!(a[idx(a, "--port") + 1], "25565");
        assert!(a.contains(&"--fullscreen".to_string()));
        assert!(!a.contains(&"--width".to_string()));
    }

    #[test]
    fn two_instances_get_distinct_dirs() {
        let a = build(&spec(modern(), "/root", "A")).unwrap();
        let b = build(&spec(modern(), "/root", "B")).unwrap();
        assert_ne!(a.cwd, b.cwd);
        assert_ne!(a.natives_dir, b.natives_dir);
        let gd = |c: &LaunchCommand| c.args[idx(&c.args, "--gameDir") + 1].clone();
        assert_ne!(gd(&a), gd(&b));
        assert!(!gd(&a).contains(".minecraft"));
    }

    #[test]
    fn splitting_user_args() {
        assert_eq!(
            split_args(r#"-Da=1  -Db="x y" 'z w'"#).unwrap(),
            vec!["-Da=1", "-Db=x y", "z w"]
        );
        assert_eq!(split_args(r#"-D"q\"q""#).unwrap(), vec![r#"-Dq"q"#]);
        assert_eq!(split_args("").unwrap(), Vec::<String>::new());
        assert!(split_args("\"abc").is_err());
    }

    #[test]
    fn server_address_parsing() {
        assert_eq!(split_server("a.b:123"), ("a.b".into(), "123".into()));
        assert_eq!(split_server("a.b"), ("a.b".into(), "25565".into()));
        assert_eq!(split_server("[::1]:25566"), ("::1".into(), "25566".into()));
    }
}
