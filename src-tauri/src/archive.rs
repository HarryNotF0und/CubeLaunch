//! Safe zip handling: every entry path is validated with `safe_join`, so archives
//! cannot write outside the target directory (zip-slip). Extraction goes to a
//! staging directory first where callers need atomicity.

use crate::error::{AppError, AppResult};
use crate::paths::safe_join;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Extract all entries (optionally only those under `prefix`, which is stripped)
/// into `dest`. Entries whose path starts with any of `exclude` are skipped.
/// Returns the list of written files.
pub fn extract(
    zip_path: &Path,
    dest: &Path,
    prefix: Option<&str>,
    exclude: &[String],
) -> AppResult<Vec<PathBuf>> {
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    let mut written = Vec::new();
    let mut total: u64 = 0;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let raw = entry.name()?.replace('\\', "/");
        let rel = match prefix {
            Some(p) => match raw.strip_prefix(p) {
                Some(r) => r.trim_start_matches('/').to_string(),
                None => continue,
            },
            None => raw.clone(),
        };
        if rel.is_empty() || exclude.iter().any(|e| rel.starts_with(e.as_str())) {
            continue;
        }
        let out = safe_join(dest, &rel).ok_or_else(|| {
            AppError::new("unsafe_archive", "压缩包包含不安全的路径，已拒绝解压").with_detail(&raw)
        })?;
        if entry.is_dir() {
            std::fs::create_dir_all(&out)?;
            continue;
        }
        // Guard against decompression bombs: 8 GiB total.
        total += entry.size();
        if total > 8 * 1024 * 1024 * 1024 {
            return Err(AppError::new("unsafe_archive", "压缩包解压后体积异常过大"));
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut f = std::fs::File::create(&out)?;
        std::io::copy(&mut entry, &mut f)?;
        written.push(out);
    }
    Ok(written)
}

/// Read a single entry into memory (bounded size).
pub fn read_entry(zip_path: &Path, name: &str) -> AppResult<Option<Vec<u8>>> {
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    let mut entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if entry.size() > 256 * 1024 * 1024 {
        return Err(AppError::new("unsafe_archive", "压缩包条目过大"));
    }
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(Some(buf))
}

pub fn list_entries(zip_path: &Path) -> AppResult<Vec<String>> {
    let file = std::fs::File::open(zip_path)?;
    let zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    Ok(zip
        .file_names()
        .filter_map(|s| s.ok().map(|s| s.to_string()))
        .collect())
}

/// Extract one entry to a file path.
pub fn extract_entry(zip_path: &Path, name: &str, out: &Path) -> AppResult<bool> {
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))?;
    let mut entry = match zip.by_name(name) {
        Ok(e) => e,
        Err(zip::result::ZipError::FileNotFound) => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = crate::download::part_path(out);
    {
        let mut f = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry, &mut f)?;
        f.flush()?;
    }
    std::fs::rename(&tmp, out)?;
    Ok(true)
}

/// Zip a directory tree into a new archive. `filter(rel_path)` decides inclusion.
pub fn zip_dir(src: &Path, out: &Path, filter: &dyn Fn(&str) -> bool) -> AppResult<u64> {
    if let Some(p) = out.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = crate::download::part_path(out);
    let mut w = zip::ZipWriter::new(std::fs::File::create(&tmp)?);
    let n = add_dir(&mut w, src, "", filter)?;
    w.finish()?;
    std::fs::rename(&tmp, out)?;
    Ok(n)
}

/// Add a directory tree to an open archive under `prefix`.
pub fn add_dir(
    writer: &mut zip::ZipWriter<std::fs::File>,
    src: &Path,
    prefix: &str,
    filter: &dyn Fn(&str) -> bool,
) -> AppResult<u64> {
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut count = 0;
    for entry in walkdir::WalkDir::new(src)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(src) else {
            continue;
        };
        let rel = rel.to_string_lossy().replace('\\', "/");
        if rel.is_empty() || !filter(&rel) {
            continue;
        }
        let name = if prefix.is_empty() {
            rel.clone()
        } else {
            format!("{prefix}/{rel}")
        };
        if entry.file_type().is_dir() {
            writer.add_directory(format!("{name}/"), opts)?;
        } else if entry.file_type().is_file() {
            writer.start_file(name, opts)?;
            let mut f = std::fs::File::open(path)?;
            std::io::copy(&mut f, writer)?;
            count += 1;
        }
    }
    Ok(count)
}

pub fn finish_zip(w: zip::ZipWriter<std::fs::File>) -> AppResult<()> {
    w.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let o = zip::write::SimpleFileOptions::default();
        for (n, d) in entries {
            w.start_file(*n, o).unwrap();
            w.write_all(d).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn rejects_zip_slip() {
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("evil.zip");
        make_zip(&z, &[("ok.txt", b"1"), ("../../escape.txt", b"2")]);
        let dest = dir.path().join("out");
        let err = extract(&z, &dest, None, &[]).unwrap_err();
        assert_eq!(err.code, "unsafe_archive");
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn extracts_with_prefix_and_exclude() {
        let dir = tempfile::tempdir().unwrap();
        let z = dir.path().join("a.zip");
        make_zip(
            &z,
            &[
                ("overrides/config/a.cfg", b"x"),
                ("overrides/mods/b.jar", b"y"),
                ("META-INF/MANIFEST.MF", b"m"),
                ("other.txt", b"z"),
            ],
        );
        let dest = dir.path().join("out");
        let w = extract(&z, &dest, Some("overrides/"), &[]).unwrap();
        assert_eq!(w.len(), 2);
        assert!(dest.join("config/a.cfg").exists());
        assert!(!dest.join("other.txt").exists());
        let dest2 = dir.path().join("out2");
        extract(&z, &dest2, None, &["META-INF/".to_string()]).unwrap();
        assert!(!dest2.join("META-INF").exists());
        assert_eq!(read_entry(&z, "other.txt").unwrap().unwrap(), b"z");
        assert!(read_entry(&z, "nope").unwrap().is_none());
    }

    #[test]
    fn zip_roundtrip_with_filter() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(src.join("saves/w")).unwrap();
        std::fs::create_dir_all(src.join("mods")).unwrap();
        std::fs::write(src.join("saves/w/level.dat"), b"l").unwrap();
        std::fs::write(src.join("mods/a.jar"), b"a").unwrap();
        let out = dir.path().join("o.zip");
        let n = zip_dir(&src, &out, &|r| !r.starts_with("saves")).unwrap();
        assert_eq!(n, 1);
        let names = list_entries(&out).unwrap();
        assert!(names.iter().any(|x| x == "mods/a.jar"));
        assert!(!names.iter().any(|x| x.starts_with("saves")));
    }
}
