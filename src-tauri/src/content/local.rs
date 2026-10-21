//! Installed content: DB records kept in sync with the instance folders. Files the
//! user dropped in manually are listed as `local` until a SHA-1 match on Modrinth
//! identifies them; nothing is labelled as an online project without that match.

use crate::db::{Db, now};
use crate::error::{AppError, AppResult};
use crate::instance::Instance;
use crate::paths::Paths;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub id: i64,
    pub instance_id: String,
    pub kind: String,
    /// File name without the `.disabled` suffix.
    pub file_name: String,
    pub enabled: bool,
    /// `modrinth` | `curseforge` | `local`
    pub source: String,
    pub project_id: Option<String>,
    pub version_id: Option<String>,
    pub version_number: Option<String>,
    pub title: Option<String>,
    pub sha1: Option<String>,
    pub sha512: Option<String>,
    pub size: Option<i64>,
    pub client_side: Option<String>,
    pub dependency_of: Option<String>,
    pub installed_at: i64,
    pub is_dir: bool,
}

const COLS: &str = "id,instance_id,kind,file_name,enabled,source,project_id,version_id,version_number,title,sha1,sha512,size,client_side,dependency_of,installed_at";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Installed> {
    Ok(Installed {
        id: r.get(0)?,
        instance_id: r.get(1)?,
        kind: r.get(2)?,
        file_name: r.get(3)?,
        enabled: r.get::<_, i64>(4)? != 0,
        source: r.get(5)?,
        project_id: r.get(6)?,
        version_id: r.get(7)?,
        version_number: r.get(8)?,
        title: r.get(9)?,
        sha1: r.get(10)?,
        sha512: r.get(11)?,
        size: r.get(12)?,
        client_side: r.get(13)?,
        dependency_of: r.get(14)?,
        installed_at: r.get(15)?,
        is_dir: false,
    })
}

pub fn records(db: &Db, instance_id: &str, kind: Option<&str>) -> AppResult<Vec<Installed>> {
    let conn = db.conn();
    let mut out = Vec::new();
    match kind {
        Some(k) => {
            let mut st = conn.prepare(&format!("SELECT {COLS} FROM content WHERE instance_id=?1 AND kind=?2 ORDER BY lower(COALESCE(title,file_name))"))?;
            for r in st.query_map(params![instance_id, k], row)? {
                out.push(r?);
            }
        }
        None => {
            let mut st = conn.prepare(&format!("SELECT {COLS} FROM content WHERE instance_id=?1 ORDER BY lower(COALESCE(title,file_name))"))?;
            for r in st.query_map(params![instance_id], row)? {
                out.push(r?);
            }
        }
    }
    Ok(out)
}

pub fn get(db: &Db, id: i64) -> AppResult<Installed> {
    db.conn()
        .query_row(
            &format!("SELECT {COLS} FROM content WHERE id=?1"),
            [id],
            row,
        )
        .map_err(|_| AppError::not_found("内容记录不存在"))
}

pub fn insert(db: &Db, r: &Installed) -> AppResult<i64> {
    let conn = db.conn();
    conn.execute(
        "INSERT INTO content(instance_id,kind,file_name,enabled,source,project_id,version_id,version_number,title,sha1,sha512,size,client_side,dependency_of,installed_at)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
         ON CONFLICT(instance_id,kind,file_name) DO UPDATE SET enabled=excluded.enabled, source=excluded.source, project_id=excluded.project_id,
           version_id=excluded.version_id, version_number=excluded.version_number, title=excluded.title, sha1=excluded.sha1, sha512=excluded.sha512,
           size=excluded.size, client_side=excluded.client_side, dependency_of=excluded.dependency_of, installed_at=excluded.installed_at",
        params![
            r.instance_id,
            r.kind,
            r.file_name,
            r.enabled as i64,
            r.source,
            r.project_id,
            r.version_id,
            r.version_number,
            r.title,
            r.sha1,
            r.sha512,
            r.size,
            r.client_side,
            r.dependency_of,
            r.installed_at
        ],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM content WHERE instance_id=?1 AND kind=?2 AND file_name=?3",
        params![r.instance_id, r.kind, r.file_name],
        |x| x.get(0),
    )?)
}

pub fn folder(paths: &Paths, inst: &Instance, kind: &str) -> AppResult<PathBuf> {
    Ok(paths
        .game_dir(&inst.dir_name)
        .join(super::folder_for(kind)?))
}

fn is_content_file(kind: &str, name: &str, is_dir: bool) -> bool {
    let n = name
        .strip_suffix(".disabled")
        .unwrap_or(name)
        .to_lowercase();
    if n.starts_with('.') || n.ends_with(".part") {
        return false;
    }
    match kind {
        "mod" => !is_dir && n.ends_with(".jar"),
        _ => is_dir || n.ends_with(".zip"),
    }
}

/// Synchronise DB records with the folder contents and return the list.
pub fn scan(db: &Db, paths: &Paths, inst: &Instance, kind: &str) -> AppResult<Vec<Installed>> {
    let dir = folder(paths, inst, kind)?;
    std::fs::create_dir_all(&dir)?;
    let mut on_disk: Vec<(String, bool, bool, PathBuf)> = Vec::new(); // (name, enabled, is_dir, path)
    for e in std::fs::read_dir(&dir)?.filter_map(|e| e.ok()) {
        let name = e.file_name().to_string_lossy().to_string();
        let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_content_file(kind, &name, is_dir) {
            continue;
        }
        let enabled = !name.ends_with(".disabled");
        let base = name.strip_suffix(".disabled").unwrap_or(&name).to_string();
        on_disk.push((base, enabled, is_dir, e.path()));
    }
    let mut recs = records(db, &inst.id, Some(kind))?;
    // remove records whose file vanished
    for r in &recs {
        if !on_disk.iter().any(|(n, ..)| n == &r.file_name) {
            db.conn()
                .execute("DELETE FROM content WHERE id=?1", [r.id])?;
        }
    }
    recs.retain(|r| on_disk.iter().any(|(n, ..)| n == &r.file_name));
    for (name, enabled, is_dir, path) in &on_disk {
        match recs.iter_mut().find(|r| &r.file_name == name) {
            Some(r) => {
                if r.enabled != *enabled {
                    db.conn().execute(
                        "UPDATE content SET enabled=?2 WHERE id=?1",
                        params![r.id, *enabled as i64],
                    )?;
                    r.enabled = *enabled;
                }
                r.is_dir = *is_dir;
            }
            None => {
                let (sha1, size) = if *is_dir {
                    (None, None)
                } else {
                    let size = std::fs::metadata(path).map(|m| m.len() as i64).ok();
                    (crate::download::sha1_file(path).ok(), size)
                };
                let mut rec = Installed {
                    id: 0,
                    instance_id: inst.id.clone(),
                    kind: kind.into(),
                    file_name: name.clone(),
                    enabled: *enabled,
                    source: "local".into(),
                    project_id: None,
                    version_id: None,
                    version_number: None,
                    title: None,
                    sha1,
                    sha512: None,
                    size,
                    client_side: None,
                    dependency_of: None,
                    installed_at: now(),
                    is_dir: *is_dir,
                };
                rec.id = insert(db, &rec)?;
                recs.push(rec);
            }
        }
    }
    recs.sort_by_key(|r| {
        r.title
            .clone()
            .unwrap_or_else(|| r.file_name.clone())
            .to_lowercase()
    });
    Ok(recs)
}

pub fn current_path(paths: &Paths, inst: &Instance, r: &Installed) -> AppResult<PathBuf> {
    let dir = folder(paths, inst, &r.kind)?;
    let name = if r.enabled {
        r.file_name.clone()
    } else {
        format!("{}.disabled", r.file_name)
    };
    crate::paths::safe_join(&dir, &name).ok_or_else(|| AppError::invalid("文件名无效"))
}

pub fn set_enabled(
    db: &Db,
    paths: &Paths,
    inst: &Instance,
    id: i64,
    enabled: bool,
) -> AppResult<()> {
    let r = get(db, id)?;
    if r.instance_id != inst.id {
        return Err(AppError::invalid("内容不属于该实例"));
    }
    if r.enabled == enabled {
        return Ok(());
    }
    let from = current_path(paths, inst, &r)?;
    let mut to_rec = r.clone();
    to_rec.enabled = enabled;
    let to = current_path(paths, inst, &to_rec)?;
    if to.exists() {
        return Err(AppError::new(
            "conflict",
            "目标文件名已存在，请先处理重复文件",
        ));
    }
    std::fs::rename(&from, &to)?;
    db.conn().execute(
        "UPDATE content SET enabled=?2 WHERE id=?1",
        params![id, enabled as i64],
    )?;
    Ok(())
}

pub fn remove(db: &Db, paths: &Paths, inst: &Instance, id: i64) -> AppResult<()> {
    let r = get(db, id)?;
    if r.instance_id != inst.id {
        return Err(AppError::invalid("内容不属于该实例"));
    }
    let p = current_path(paths, inst, &r)?;
    if p.is_dir() {
        std::fs::remove_dir_all(&p)?;
    } else if p.exists() {
        std::fs::remove_file(&p)?;
    }
    db.conn().execute("DELETE FROM content WHERE id=?1", [id])?;
    Ok(())
}

/// Move a file into the instance's content backup folder and record it for rollback.
pub fn archive_for_rollback(
    db: &Db,
    paths: &Paths,
    inst: &Instance,
    r: &Installed,
) -> AppResult<()> {
    let src = current_path(paths, inst, r)?;
    if !src.is_file() {
        return Ok(());
    }
    let dir = paths.backups_dir(&inst.dir_name).join("content");
    std::fs::create_dir_all(&dir)?;
    let dest = dir.join(format!("{}-{}", now(), r.file_name));
    std::fs::rename(&src, &dest)?;
    if let Some(pid) = &r.project_id {
        db.conn().execute(
            "INSERT INTO content_history(instance_id,kind,project_id,file_name,backup_path,version_id,version_number,source,sha1,sha512,replaced_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![inst.id, r.kind, pid, r.file_name, dest.to_string_lossy(), r.version_id, r.version_number, r.source, r.sha1, r.sha512, now()],
        )?;
    }
    db.conn()
        .execute("DELETE FROM content WHERE id=?1", [r.id])?;
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: i64,
    pub project_id: String,
    pub file_name: String,
    pub version_number: Option<String>,
    pub replaced_at: i64,
}

pub fn history(db: &Db, instance_id: &str, project_id: &str) -> AppResult<Vec<HistoryEntry>> {
    let conn = db.conn();
    let mut st = conn.prepare(
        "SELECT id,project_id,file_name,version_number,replaced_at FROM content_history WHERE instance_id=?1 AND project_id=?2 ORDER BY replaced_at DESC, id DESC",
    )?;
    let v = st
        .query_map(params![instance_id, project_id], |r| {
            Ok(HistoryEntry {
                id: r.get(0)?,
                project_id: r.get(1)?,
                file_name: r.get(2)?,
                version_number: r.get(3)?,
                replaced_at: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(v)
}

/// Restore a previous version: current file goes to history, old file comes back.
pub fn rollback(db: &Db, paths: &Paths, inst: &Instance, history_id: i64) -> AppResult<()> {
    #[allow(clippy::type_complexity)]
    let (kind, pid, file_name, backup, vid, vnum, source, sha1, sha512): (String, String, String, String, Option<String>, Option<String>, String, Option<String>, Option<String>) =
        db.conn().query_row(
            "SELECT kind,project_id,file_name,backup_path,version_id,version_number,source,sha1,sha512 FROM content_history WHERE id=?1 AND instance_id=?2",
            params![history_id, inst.id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?)),
        ).map_err(|_| AppError::not_found("没有可回退的历史版本"))?;
    let backup = PathBuf::from(backup);
    if !backup.is_file() || !backup.starts_with(paths.backups_dir(&inst.dir_name)) {
        return Err(AppError::not_found("历史版本文件已不存在"));
    }
    let current: Option<Installed> = records(db, &inst.id, Some(&kind))?
        .into_iter()
        .find(|r| r.project_id.as_deref() == Some(pid.as_str()));
    if let Some(c) = &current {
        archive_for_rollback(db, paths, inst, c)?;
    }
    let dest = folder(paths, inst, &kind)?.join(&file_name);
    std::fs::rename(&backup, &dest)?;
    db.conn()
        .execute("DELETE FROM content_history WHERE id=?1", [history_id])?;
    insert(
        db,
        &Installed {
            id: 0,
            instance_id: inst.id.clone(),
            kind,
            file_name,
            enabled: true,
            source,
            project_id: Some(pid),
            version_id: vid,
            version_number: vnum,
            title: current.as_ref().and_then(|c| c.title.clone()),
            sha1,
            sha512,
            size: std::fs::metadata(&dest).map(|m| m.len() as i64).ok(),
            client_side: current.as_ref().and_then(|c| c.client_side.clone()),
            dependency_of: None,
            installed_at: now(),
            is_dir: false,
        },
    )?;
    Ok(())
}

pub fn file_exists(dir: &Path, name: &str) -> bool {
    dir.join(name).exists() || dir.join(format!("{name}.disabled")).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::instance::{NewInstance, create};

    fn setup() -> (tempfile::TempDir, Db, Paths, Instance) {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths::new(d.path());
        paths.ensure().unwrap();
        let db = Db::open_in_memory().unwrap();
        let inst = create(
            &db,
            &paths,
            &NewInstance {
                name: "M".into(),
                mc_version: "1.21.1".into(),
                loader: "fabric".into(),
                loader_version: Some("0.17.2".into()),
                group: None,
                icon: None,
            },
        )
        .unwrap();
        (d, db, paths, inst)
    }

    #[test]
    fn scan_toggle_remove() {
        let (_d, db, paths, inst) = setup();
        let mods = paths.game_dir(&inst.dir_name).join("mods");
        std::fs::write(mods.join("a.jar"), b"a").unwrap();
        std::fs::write(mods.join("b.jar.disabled"), b"b").unwrap();
        std::fs::write(mods.join("notes.txt"), b"x").unwrap();
        let l = scan(&db, &paths, &inst, "mod").unwrap();
        assert_eq!(l.len(), 2);
        let a = l.iter().find(|r| r.file_name == "a.jar").unwrap();
        assert_eq!(a.source, "local");
        assert!(a.sha1.is_some());
        assert!(!l.iter().find(|r| r.file_name == "b.jar").unwrap().enabled);

        set_enabled(&db, &paths, &inst, a.id, false).unwrap();
        assert!(mods.join("a.jar.disabled").exists());
        assert!(!mods.join("a.jar").exists());
        set_enabled(&db, &paths, &inst, a.id, true).unwrap();
        assert!(mods.join("a.jar").exists());

        remove(&db, &paths, &inst, a.id).unwrap();
        assert!(!mods.join("a.jar").exists());
        // a file deleted outside the launcher disappears from the list
        std::fs::remove_file(mods.join("b.jar.disabled")).unwrap();
        assert!(scan(&db, &paths, &inst, "mod").unwrap().is_empty());
    }

    #[test]
    fn update_history_and_rollback() {
        let (_d, db, paths, inst) = setup();
        let mods = paths.game_dir(&inst.dir_name).join("mods");
        std::fs::write(mods.join("sodium-1.jar"), b"v1").unwrap();
        let mut r = scan(&db, &paths, &inst, "mod").unwrap().remove(0);
        r.source = "modrinth".into();
        r.project_id = Some("AANobbMI".into());
        r.version_number = Some("1".into());
        insert(&db, &r).unwrap();
        // simulate an update: archive old, place new
        archive_for_rollback(&db, &paths, &inst, &r).unwrap();
        std::fs::write(mods.join("sodium-2.jar"), b"v2").unwrap();
        let mut n = r.clone();
        n.file_name = "sodium-2.jar".into();
        n.version_number = Some("2".into());
        insert(&db, &n).unwrap();
        let h = history(&db, &inst.id, "AANobbMI").unwrap();
        assert_eq!(h.len(), 1);
        rollback(&db, &paths, &inst, h[0].id).unwrap();
        assert!(mods.join("sodium-1.jar").exists());
        assert!(!mods.join("sodium-2.jar").exists());
        let recs = records(&db, &inst.id, Some("mod")).unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].version_number.as_deref(), Some("1"));
        // the newer version is now in history and can be restored again
        assert_eq!(
            history(&db, &inst.id, "AANobbMI").unwrap()[0].file_name,
            "sodium-2.jar"
        );
    }
}
