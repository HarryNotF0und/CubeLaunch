//! OS credential store (Windows Credential Manager / macOS Keychain / Secret Service).
//! Secrets never go to SQLite, config files or logs. Long values are split into
//! chunks because Windows limits a credential blob to 2560 bytes.

use crate::error::{AppError, AppResult};

const SERVICE: &str = "CubeLaunch";
const CHUNK: usize = 1000;

fn entry(key: &str) -> AppResult<keyring::Entry> {
    keyring::Entry::new(SERVICE, key)
        .map_err(|e| AppError::new("secret_store", "无法访问系统凭据存储").with_detail(e))
}

pub fn set(key: &str, value: &str) -> AppResult<()> {
    delete(key)?;
    let chunks: Vec<&str> = split(value);
    entry(key)?
        .set_password(&format!("chunks:{}", chunks.len()))
        .map_err(|e| AppError::new("secret_store", "无法写入系统凭据存储").with_detail(e))?;
    for (i, c) in chunks.iter().enumerate() {
        entry(&format!("{key}#{i}"))?
            .set_password(c)
            .map_err(|e| AppError::new("secret_store", "无法写入系统凭据存储").with_detail(e))?;
    }
    Ok(())
}

pub fn get(key: &str) -> AppResult<Option<String>> {
    let head = match entry(key)?.get_password() {
        Ok(h) => h,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(e) => return Err(AppError::new("secret_store", "无法读取系统凭据存储").with_detail(e)),
    };
    let Some(n) = head
        .strip_prefix("chunks:")
        .and_then(|n| n.parse::<usize>().ok())
    else {
        return Ok(Some(head));
    };
    let mut out = String::new();
    for i in 0..n {
        match entry(&format!("{key}#{i}"))?.get_password() {
            Ok(c) => out.push_str(&c),
            Err(_) => return Ok(None),
        }
    }
    Ok(Some(out))
}

pub fn delete(key: &str) -> AppResult<()> {
    if let Ok(e) = entry(key) {
        if let Ok(h) = e.get_password()
            && let Some(n) = h
                .strip_prefix("chunks:")
                .and_then(|n| n.parse::<usize>().ok())
        {
            for i in 0..n {
                if let Ok(c) = entry(&format!("{key}#{i}")) {
                    let _ = c.delete_credential();
                }
            }
        }
        let _ = e.delete_credential();
    }
    Ok(())
}

fn split(s: &str) -> Vec<&str> {
    let mut v = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let mut end = CHUNK.min(rest.len());
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        v.push(&rest[..end]);
        rest = &rest[end..];
    }
    if v.is_empty() {
        v.push("");
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting() {
        let s = "a".repeat(2500);
        let parts = split(&s);
        assert_eq!(parts.len(), 3);
        assert_eq!(parts.concat(), s);
        assert_eq!(split(""), vec![""]);
        let u = "中".repeat(800); // 2400 bytes, multi-byte boundaries
        assert_eq!(split(&u).concat(), u);
    }

    /// Real credential store roundtrip; run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn keyring_roundtrip() {
        let key = "cubelaunch-test-key";
        let v = "x".repeat(3000);
        set(key, &v).unwrap();
        assert_eq!(get(key).unwrap().unwrap(), v);
        delete(key).unwrap();
        assert!(get(key).unwrap().is_none());
    }
}
