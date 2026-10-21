//! World backups: zip a save folder into `instances/<dir>/backups/`, list, restore
//! and prune. Restoring first backs up the current world, so it is reversible.

use crate::error::{AppError, AppResult};
use crate::instance::Instance;
use crate::paths::{Paths, safe_join};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub file_name: String,
    pub world: String,
    pub size_bytes: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct World {
    pub name: String,
    pub size_bytes: u64,
    pub last_modified: i64,
}

fn ts() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

pub fn list_worlds(paths: &Paths, inst: &Instance) -> AppResult<Vec<World>> {
    let saves = paths.game_dir(&inst.dir_name).join("saves");
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&saves) {
        for e in rd.filter_map(|e| e.ok()) {
            if !e.path().join("level.dat").exists() {
                continue;
            }
            let modified = e
                .path()
                .join("level.dat")
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.push(World {
                name: e.file_name().to_string_lossy().into(),
                size_bytes: crate::instance::dir_size(&e.path()),
                last_modified: modified,
            });
        }
    }
    out.sort_by(|a, b| b.last_modified.cmp(&a.last_modified));
    Ok(out)
}

fn world_dir(paths: &Paths, inst: &Instance, world: &str) -> AppResult<PathBuf> {
    let saves = paths.game_dir(&inst.dir_name).join("saves");
    if world.contains('/') || world.contains('\\') {
        return Err(AppError::invalid("存档名称无效"));
    }
    safe_join(&saves, world).ok_or_else(|| AppError::invalid("存档名称无效"))
}

pub fn backup_world(paths: &Paths, inst: &Instance, world: &str) -> AppResult<Backup> {
    let src = world_dir(paths, inst, world)?;
    if !src.is_dir() {
        return Err(AppError::not_found("存档不存在"));
    }
    let stamp = ts();
    let mut name = format!("{world}__{stamp}.zip");
    let mut i = 1;
    while paths.backups_dir(&inst.dir_name).join(&name).exists() {
        name = format!("{world}__{stamp}-{i}.zip");
        i += 1;
    }
    let out = paths.backups_dir(&inst.dir_name).join(&name);
    crate::archive::zip_dir(&src, &out, &|rel| rel != "session.lock")?;
    Ok(Backup {
        file_name: name,
        world: world.into(),
        size_bytes: std::fs::metadata(&out)?.len(),
        created_at: crate::db::now(),
    })
}

pub fn backup_all_worlds(paths: &Paths, inst: &Instance, keep: u32) -> AppResult<usize> {
    let worlds = list_worlds(paths, inst)?;
    for w in &worlds {
        backup_world(paths, inst, &w.name)?;
        prune(paths, inst, &w.name, keep)?;
    }
    Ok(worlds.len())
}

pub fn list_backups(paths: &Paths, inst: &Instance) -> AppResult<Vec<Backup>> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(paths.backups_dir(&inst.dir_name)) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            let Some(stem) = n.strip_suffix(".zip") else {
                continue;
            };
            let Some((world, _)) = stem.rsplit_once("__") else {
                continue;
            };
            let m = e.metadata()?;
            let created = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            out.push(Backup {
                file_name: n.clone(),
                world: world.into(),
                size_bytes: m.len(),
                created_at: created,
            });
        }
    }
    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then(b.file_name.cmp(&a.file_name))
    });
    Ok(out)
}

pub fn prune(paths: &Paths, inst: &Instance, world: &str, keep: u32) -> AppResult<()> {
    let list: Vec<Backup> = list_backups(paths, inst)?
        .into_iter()
        .filter(|b| b.world == world)
        .collect();
    for b in list.into_iter().skip(keep.max(1) as usize) {
        let _ = std::fs::remove_file(paths.backups_dir(&inst.dir_name).join(&b.file_name));
    }
    Ok(())
}

fn backup_path(paths: &Paths, inst: &Instance, file: &str) -> AppResult<PathBuf> {
    if file.contains('/') || file.contains('\\') || !file.ends_with(".zip") {
        return Err(AppError::invalid("备份文件名无效"));
    }
    Ok(paths.backups_dir(&inst.dir_name).join(file))
}

/// Restore a backup. The current world (if any) is backed up first.
pub fn restore(paths: &Paths, inst: &Instance, file: &str) -> AppResult<()> {
    let zip = backup_path(paths, inst, file)?;
    let world = file
        .strip_suffix(".zip")
        .and_then(|s| s.rsplit_once("__"))
        .map(|(w, _)| w.to_string())
        .ok_or_else(|| AppError::invalid("备份文件名无效"))?;
    let target = world_dir(paths, inst, &world)?;
    let staging = paths
        .game_dir(&inst.dir_name)
        .join("saves")
        .join(format!(".restore-{}", uuid::Uuid::new_v4().simple()));
    crate::archive::extract(&zip, &staging, None, &[]).inspect_err(|_| {
        let _ = std::fs::remove_dir_all(&staging);
    })?;
    if target.exists() {
        backup_world(paths, inst, &world)?;
        let old = target.with_file_name(format!(".old-{}", uuid::Uuid::new_v4().simple()));
        std::fs::rename(&target, &old)?;
        if let Err(e) = std::fs::rename(&staging, &target) {
            let _ = std::fs::rename(&old, &target);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(&old);
    } else {
        std::fs::rename(&staging, &target)?;
    }
    Ok(())
}

pub fn delete_backup(paths: &Paths, inst: &Instance, file: &str) -> AppResult<()> {
    std::fs::remove_file(backup_path(paths, inst, file)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::instance::{NewInstance, create};

    #[test]
    fn backup_restore_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        paths.ensure().unwrap();
        let db = Db::open_in_memory().unwrap();
        let inst = create(
            &db,
            &paths,
            &NewInstance {
                name: "B".into(),
                mc_version: "1.21.1".into(),
                loader: "vanilla".into(),
                loader_version: None,
                group: None,
                icon: None,
            },
        )
        .unwrap();
        let w = paths
            .game_dir(&inst.dir_name)
            .join("saves")
            .join("我的世界");
        std::fs::create_dir_all(w.join("region")).unwrap();
        std::fs::write(w.join("level.dat"), b"v1").unwrap();
        std::fs::write(w.join("region/r.mca"), b"r").unwrap();
        assert_eq!(list_worlds(&paths, &inst).unwrap().len(), 1);
        let b = backup_world(&paths, &inst, "我的世界").unwrap();
        std::fs::write(w.join("level.dat"), b"v2").unwrap();
        restore(&paths, &inst, &b.file_name).unwrap();
        assert_eq!(std::fs::read(w.join("level.dat")).unwrap(), b"v1");
        assert!(w.join("region/r.mca").exists());
        // restoring created a safety backup of v2
        assert!(list_backups(&paths, &inst).unwrap().len() >= 2);
        assert!(restore(&paths, &inst, "../x.zip").is_err());
        prune(&paths, &inst, "我的世界", 1).unwrap();
        assert_eq!(list_backups(&paths, &inst).unwrap().len(), 1);
    }
}
