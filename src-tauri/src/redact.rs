//! Log / error redaction. Removes tokens, keys and user home paths before text is
//! written to logs, shown as technical detail, or exported in crash reports.

use regex::Regex;
use std::sync::OnceLock;

struct Rules {
    patterns: Vec<(Regex, &'static str)>,
}

fn rules() -> &'static Rules {
    static R: OnceLock<Rules> = OnceLock::new();
    R.get_or_init(|| {
        let p = |s: &str| Regex::new(s).expect("valid redaction regex");
        Rules {
            patterns: vec![
                // --accessToken <token> and similar CLI forms
                (p(r"(?i)(--accessToken\s+)\S+"), "${1}<redacted>"),
                (p(r"(?i)(--xuid\s+)\S+"), "${1}<redacted>"),
                // JSON / query style secrets
                (
                    p(r#"(?i)("?(?:access_token|refresh_token|accessToken|refreshToken|id_token|Token|x-api-key|api_key|apiKey|client_secret|password)"?\s*[:=]\s*"?)[^"\s,&}]+"#),
                    "${1}<redacted>",
                ),
                // Authorization headers
                (p(r"(?i)(authorization:\s*(?:bearer|xbl3\.0)\s+)\S+"), "${1}<redacted>"),
                (p(r"(?i)(XBL3\.0 x=)[^;\s]+;\S+"), "${1}<redacted>"),
                // JWT-like blobs
                (p(r"eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{5,}"), "<redacted-jwt>"),
                // Microsoft refresh tokens (M.C1xx_...)
                (p(r"M\.[A-Z0-9]{2,6}_[A-Za-z0-9!*$._-]{20,}"), "<redacted-token>"),
                // Session id style "token:<...>:<uuid>"
                (p(r"(?i)(session id is )\S+"), "${1}<redacted>"),
                (p(r"(?i)(token:)[A-Za-z0-9._-]{16,}"), "${1}<redacted>"),
            ],
        }
    })
}

fn home_dir_patterns() -> &'static Vec<(String, String)> {
    static H: OnceLock<Vec<(String, String)>> = OnceLock::new();
    H.get_or_init(|| {
        let mut v = Vec::new();
        if let Some(home) = dirs::home_dir() {
            let s = home.to_string_lossy().to_string();
            if s.len() > 3 {
                v.push((s.clone(), "~".to_string()));
                v.push((s.replace('\\', "/"), "~".to_string()));
                v.push((s.replace('\\', "\\\\"), "~".to_string()));
            }
        }
        v
    })
}

/// Redact secrets. Paths under the user's home are shortened to `~` so exported
/// logs do not leak the OS account name.
pub fn redact(input: &str) -> String {
    let mut out = input.to_string();
    for (re, rep) in &rules().patterns {
        out = re.replace_all(&out, *rep).into_owned();
    }
    for (from, to) in home_dir_patterns() {
        if out.contains(from.as_str()) {
            out = out.replace(from.as_str(), to);
        }
    }
    out
}

/// Redact secrets only, keeping paths (used for the in-app live log view, which
/// is local and where full paths help).
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_string();
    for (re, rep) in &rules().patterns {
        out = re.replace_all(&out, *rep).into_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_access_token_argument() {
        let s = "java -cp x Main --username Steve --accessToken abc.def.ghi --xuid 123";
        let r = redact(s);
        assert!(!r.contains("abc.def.ghi"));
        assert!(!r.contains("123"));
        assert!(r.contains("--username Steve"));
    }

    #[test]
    fn redacts_json_tokens_and_jwt() {
        let s = r#"{"access_token":"secretvalue","refresh_token":"M.C123_BAY.0.U.-abcdefghijklmnopqrstuvwxyz"}"#;
        let r = redact(s);
        assert!(!r.contains("secretvalue"));
        assert!(!r.contains("abcdefghijklmnopqrstuvwxyz"));
        let jwt = "token eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N";
        assert!(!redact(jwt).contains("eyJhbGci"));
    }

    #[test]
    fn redacts_api_key_header() {
        let r = redact("x-api-key: $2a$10$abcdefghijklmnop");
        assert!(!r.contains("abcdefghijklmnop"), "{r}");
    }

    #[test]
    fn keeps_normal_text() {
        let s = "[Render thread/INFO]: Loaded 7 mods";
        assert_eq!(redact(s), s);
    }
}
