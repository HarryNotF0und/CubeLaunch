//! Reuse game files that already exist in another launcher's folder (official
//! launcher, HMCL, Prism/MultiMC) when importing an instance, instead of
//! downloading them again. A file is reused only when its size and hash match what
//! the download would fetch; it is hard-linked (or copied) into the shared store
//! through a temp file, so a failed copy never leaves a partial file behind.

use crate::download::{FileSpec, Hash, part_path, verify_hash};
use std::path::{Path, PathBuf};

/// Folders that look like a launcher's game-file store (contain `libraries/` or
/// `assets/`), searched from the imported game dir upwards. Covers `.minecraft`
/// itself, HMCL's `.minecraft/versions/<id>` and Prism's `<data>/instances/<name>/.minecraft`.
pub fn roots_for(game_dir: &Path) -> Vec<PathBuf> {
    game_dir
        .ancestors()
        .take(4)
        .filter(|d| d.join("libraries").is_dir() || d.join("assets").is_dir())
        .map(Path::to_path_buf)
        .collect()
}

/// Fill files missing from `shared` with verified copies from `roots`.
/// Returns how many files were reused.
pub fn fill(files: &[FileSpec], shared: &Path, roots: &[PathBuf]) -> usize {
    if roots.is_empty() || files.is_empty() {
        return 0;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(8);
    let chunk = files.len().div_ceil(threads);
    std::thread::scope(|s| {
        let workers: Vec<_> = files
            .chunks(chunk)
            .map(|part| s.spawn(move || part.iter().filter(|f| fill_one(f, shared, roots)).count()))
            .collect();
        workers.into_iter().map(|w| w.join().unwrap_or(0)).sum()
    })
}

/// A spec for a file whose only known property is its SHA-1 (installer outputs).
pub fn sha1_spec(dest: PathBuf, sha1: &str) -> FileSpec {
    FileSpec {
        urls: vec![],
        dest,
        size: None,
        hash: Some(Hash::sha1(sha1)),
        verify_existing: false,
    }
}

/// Whether `f` is missing from `shared` but some file in `roots` might replace it
/// (exists with a matching size); cheap, no hashing.
pub fn has_source(f: &FileSpec, shared: &Path, roots: &[PathBuf]) -> bool {
    let Ok(rel) = f.dest.strip_prefix(shared) else {
        return false;
    };
    !f.dest.exists()
        && sources(rel, roots).iter().any(|s| {
            std::fs::metadata(s).is_ok_and(|m| m.is_file() && f.size.is_none_or(|n| n == m.len()))
        })
}

fn fill_one(f: &FileSpec, shared: &Path, roots: &[PathBuf]) -> bool {
    // Never reuse a file that cannot be verified.
    let Some(hash) = &f.hash else {
        return false;
    };
    let Ok(rel) = f.dest.strip_prefix(shared) else {
        return false;
    };
    if f.dest.exists() {
        return false; // the download engine checks existing files itself
    }
    for src in sources(rel, roots) {
        let Ok(meta) = std::fs::metadata(&src) else {
            continue;
        };
        if !meta.is_file() || f.size.is_some_and(|s| s != meta.len()) {
            continue;
        }
        if verify_hash(&src, hash).unwrap_or(false) && place(&src, &f.dest).is_ok() {
            return true;
        }
    }
    false
}

/// Where a shared-store file (`rel`, e.g. `libraries/...`) may live in another launcher.
fn sources(rel: &Path, roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let client_jar = client_jar_version(rel);
    for r in roots {
        out.push(r.join(rel));
        if let Some(mc) = &client_jar {
            // Prism keeps the client jar as a maven library; HMCL names the jar after
            // the version folder ("我的整合包/我的整合包.jar"). The hash check decides.
            out.push(
                r.join("libraries/com/mojang/minecraft")
                    .join(mc)
                    .join(format!("minecraft-{mc}-client.jar")),
            );
            if let Ok(rd) = std::fs::read_dir(r.join("versions")) {
                for e in rd.filter_map(|e| e.ok()) {
                    let id = e.file_name().to_string_lossy().to_string();
                    if id != *mc {
                        out.push(e.path().join(format!("{id}.jar")));
                    }
                }
            }
        }
    }
    out
}

/// `versions/<id>/<id>.jar` → `<id>`.
fn client_jar_version(rel: &Path) -> Option<String> {
    let parts: Vec<_> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect();
    match parts.as_slice() {
        [v, id, jar] if v == "versions" && *jar == format!("{id}.jar") => Some(id.clone()),
        _ => None,
    }
}

fn place(src: &Path, dest: &Path) -> std::io::Result<()> {
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    let tmp = part_path(dest);
    let _ = std::fs::remove_file(&tmp);
    // Hard links are safe here: neither side rewrites these files in place
    // (downloads always replace via rename), and they save the disk space.
    if std::fs::hard_link(src, &tmp).is_err() {
        std::fs::copy(src, &tmp)?;
    }
    std::fs::rename(&tmp, dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha1_of(b: &[u8]) -> String {
        use sha1::Digest;
        hex::encode(sha1::Sha1::digest(b))
    }

    #[test]
    fn reuses_only_files_with_matching_hash() {
        let t = tempfile::tempdir().unwrap();
        let other = t.path().join(".minecraft");
        let shared = t.path().join("shared");
        let lib = "libraries/org/x/x/1/x-1.jar";
        std::fs::create_dir_all(other.join("libraries/org/x/x/1")).unwrap();
        std::fs::write(other.join(lib), b"good").unwrap();
        std::fs::create_dir_all(other.join("assets/objects/ab")).unwrap();
        std::fs::write(other.join("assets/objects/ab/abc"), b"tampered").unwrap();

        let roots = roots_for(&other.join("versions/我的整合包"));
        assert_eq!(roots, vec![other.clone()]);

        let good = sha1_spec(shared.join(lib), &sha1_of(b"good"));
        let mut bad = sha1_spec(shared.join("assets/objects/ab/abc"), &sha1_of(b"original"));
        bad.size = Some(8);
        let missing = sha1_spec(shared.join("libraries/none.jar"), &sha1_of(b"x"));
        assert_eq!(fill(&[good, bad, missing], &shared, &roots), 1);
        assert_eq!(std::fs::read(shared.join(lib)).unwrap(), b"good");
        assert!(!shared.join("assets/objects/ab/abc").exists());
        assert!(!part_path(&shared.join(lib)).exists());
    }

    #[test]
    fn finds_client_jar_under_other_launcher_names() {
        let t = tempfile::tempdir().unwrap();
        let shared = t.path().join("shared");
        let hmcl = t.path().join("hmcl/.minecraft");
        std::fs::create_dir_all(hmcl.join("versions/整合包")).unwrap();
        std::fs::create_dir_all(hmcl.join("libraries")).unwrap();
        std::fs::write(hmcl.join("versions/整合包/整合包.jar"), b"client").unwrap();
        let prism = t.path().join("prism");
        let pj = prism.join("libraries/com/mojang/minecraft/1.20.1");
        std::fs::create_dir_all(&pj).unwrap();
        std::fs::write(pj.join("minecraft-1.20.1-client.jar"), b"client2").unwrap();

        let a = sha1_spec(
            shared.join("versions/1.21.1/1.21.1.jar"),
            &sha1_of(b"client"),
        );
        assert_eq!(fill(&[a], &shared, std::slice::from_ref(&hmcl)), 1);
        let b = sha1_spec(
            shared.join("versions/1.20.1/1.20.1.jar"),
            &sha1_of(b"client2"),
        );
        assert_eq!(
            fill(
                &[b],
                &shared,
                &roots_for(&prism.join("instances/p/.minecraft"))
            ),
            1
        );
        assert_eq!(
            std::fs::read(shared.join("versions/1.20.1/1.20.1.jar")).unwrap(),
            b"client2"
        );
    }
}
