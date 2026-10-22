//! Game instances. An instance = one isolated game directory + chosen Minecraft
//! version + optional loader. Many instances may share one Minecraft version; only
//! read-only files (versions, libraries, assets, runtimes) are shared.

use crate::db::{Db, now};
use crate::error::{AppError, AppResult};
use crate::paths::{Paths, sanitize_dir_name};
use crate::settings::InstanceSettings;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Directories created inside every game dir.
pub const GAME_SUBDIRS: &[&str] = &[
    "mods",
    "config",
    "saves",
    "resourcepacks",
    "shaderpacks",
    "screenshots",
    "logs",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub id: String,
    pub name: String,
    pub dir_name: String,
    pub mc_version: String,
    /// `vanilla` | `fabric` | `forge` | `neoforge`
    pub loader: String,
    pub loader_version: Option<String>,
    /// OptiFine edition (e.g. `HD_U_J1`) when installed.
    pub optifine: Option<String>,
    /// Version id used to launch (vanilla id or loader child id).
    pub version_id: Option<String>,
    pub group: Option<String>,
    pub favorite: bool,
    pub icon: Option<String>,
    pub settings: InstanceSettings,
    /// `pending` | `installing` | `ready` | `broken`
    pub install_state: String,
    pub created_at: i64,
    pub last_played: Option<i64>,
    pub play_time_secs: i64,
}

const COLS: &str = "id,name,dir_name,mc_version,loader,loader_version,optifine,version_id,group_name,favorite,icon,settings,install_state,created_at,last_played,play_time_secs";

fn from_row(r: &Row) -> rusqlite::Result<Instance> {
    let settings: String = r.get(11)?;
    Ok(Instance {
        id: r.get(0)?,
        name: r.get(1)?,
        dir_name: r.get(2)?,
        mc_version: r.get(3)?,
        loader: r.get(4)?,
        loader_version: r.get(5)?,
        optifine: r.get(6)?,
        version_id: r.get(7)?,
        group: r.get(8)?,
        favorite: r.get::<_, i64>(9)? != 0,
        icon: r.get(10)?,
        settings: serde_json::from_str(&settings).unwrap_or_default(),
        install_state: r.get(12)?,
        created_at: r.get(13)?,
        last_played: r.get(14)?,
        play_time_secs: r.get(15)?,
    })
}

pub fn list(db: &Db) -> AppResult<Vec<Instance>> {
    let conn = db.conn();
    let mut st = conn.prepare(&format!(
        "SELECT {COLS} FROM instances ORDER BY favorite DESC, COALESCE(last_played, created_at) DESC"
    ))?;
    let rows = st.query_map([], from_row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

pub fn get(db: &Db, id: &str) -> AppResult<Instance> {
    let conn = db.conn();
    conn.query_row(
        &format!("SELECT {COLS} FROM instances WHERE id=?1"),
        [id],
        from_row,
    )
    .optional()?
    .ok_or_else(|| AppError::not_found("实例不存在或已被删除"))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewInstance {
    pub name: String,
    pub mc_version: String,
    #[serde(default = "vanilla")]
    pub loader: String,
    pub loader_version: Option<String>,
    pub group: Option<String>,
    pub icon: Option<String>,
}

fn vanilla() -> String {
    "vanilla".into()
}

pub fn validate_loader(loader: &str) -> AppResult<()> {
    if ["vanilla", "fabric", "forge", "neoforge"].contains(&loader) {
        Ok(())
    } else {
        Err(AppError::invalid(format!("不支持的加载器：{loader}")))
    }
}

fn unique_dir_name(db: &Db, paths: &Paths, name: &str) -> AppResult<String> {
    let base = sanitize_dir_name(name);
    let conn = db.conn();
    for i in 0..1000 {
        let cand = if i == 0 {
            base.clone()
        } else {
            format!("{base} ({i})")
        };
        let taken: bool = conn
            .query_row(
                "SELECT 1 FROM instances WHERE dir_name=?1 COLLATE NOCASE",
                [&cand],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false);
        if !taken && !paths.instance_dir(&cand).exists() {
            return Ok(cand);
        }
    }
    Err(AppError::new("io", "无法为实例分配目录名"))
}

pub fn create(db: &Db, paths: &Paths, n: &NewInstance) -> AppResult<Instance> {
    let name = n.name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("实例名称不能为空"));
    }
    if name.chars().count() > 64 {
        return Err(AppError::invalid("实例名称不能超过 64 个字符"));
    }
    validate_loader(&n.loader)?;
    if n.loader != "vanilla" && n.loader_version.as_deref().unwrap_or("").is_empty() {
        return Err(AppError::invalid("请选择加载器版本"));
    }
    let dir_name = unique_dir_name(db, paths, name)?;
    let game = paths.game_dir(&dir_name);
    for sub in GAME_SUBDIRS {
        std::fs::create_dir_all(game.join(sub))?;
    }
    let inst = Instance {
        id: uuid::Uuid::new_v4().simple().to_string(),
        name: name.to_string(),
        dir_name,
        mc_version: n.mc_version.clone(),
        loader: n.loader.clone(),
        loader_version: if n.loader == "vanilla" {
            None
        } else {
            n.loader_version.clone()
        },
        optifine: None,
        version_id: None,
        group: n.group.clone().filter(|g| !g.trim().is_empty()),
        favorite: false,
        icon: n.icon.clone(),
        settings: InstanceSettings::default(),
        install_state: "pending".into(),
        created_at: now(),
        last_played: None,
        play_time_secs: 0,
    };
    insert(db, &inst)?;
    Ok(inst)
}

pub fn insert(db: &Db, i: &Instance) -> AppResult<()> {
    db.conn().execute(
        &format!("INSERT INTO instances({COLS}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"),
        params![
            i.id,
            i.name,
            i.dir_name,
            i.mc_version,
            i.loader,
            i.loader_version,
            i.optifine,
            i.version_id,
            i.group,
            i.favorite as i64,
            i.icon,
            serde_json::to_string(&i.settings)?,
            i.install_state,
            i.created_at,
            i.last_played,
            i.play_time_secs
        ],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstancePatch {
    pub name: Option<String>,
    /// `Some("")` clears the group.
    pub group: Option<String>,
    pub favorite: Option<bool>,
    pub icon: Option<String>,
    pub settings: Option<InstanceSettings>,
}

pub fn update(db: &Db, id: &str, p: &InstancePatch) -> AppResult<Instance> {
    let mut inst = get(db, id)?;
    if let Some(n) = &p.name {
        let n = n.trim();
        if n.is_empty() || n.chars().count() > 64 {
            return Err(AppError::invalid("实例名称需为 1–64 个字符"));
        }
        inst.name = n.into();
    }
    if let Some(g) = &p.group {
        inst.group = Some(g.trim().to_string()).filter(|g| !g.is_empty());
    }
    if let Some(f) = p.favorite {
        inst.favorite = f;
    }
    if let Some(i) = &p.icon {
        inst.icon = Some(i.clone()).filter(|s| !s.is_empty());
    }
    if let Some(s) = &p.settings {
        if let Some(m) = &s.memory {
            crate::settings::validate_memory(m)?;
        }
        if let Some(a) = &s.jvm_args {
            crate::settings::validate_args(a, true)?;
        }
        if let Some(a) = &s.game_args {
            crate::settings::validate_args(a, false)?;
        }
        inst.settings = s.clone();
    }
    db.conn().execute(
        "UPDATE instances SET name=?2, group_name=?3, favorite=?4, icon=?5, settings=?6 WHERE id=?1",
        params![id, inst.name, inst.group, inst.favorite as i64, inst.icon, serde_json::to_string(&inst.settings)?],
    )?;
    Ok(inst)
}

pub fn set_install_state(
    db: &Db,
    id: &str,
    state: &str,
    version_id: Option<&str>,
) -> AppResult<()> {
    match version_id {
        Some(v) => db.conn().execute(
            "UPDATE instances SET install_state=?2, version_id=?3 WHERE id=?1",
            params![id, state, v],
        )?,
        None => db.conn().execute(
            "UPDATE instances SET install_state=?2 WHERE id=?1",
            params![id, state],
        )?,
    };
    Ok(())
}

pub fn set_loader(db: &Db, id: &str, loader: &str, loader_version: Option<&str>) -> AppResult<()> {
    validate_loader(loader)?;
    db.conn().execute(
        "UPDATE instances SET loader=?2, loader_version=?3 WHERE id=?1",
        params![id, loader, loader_version],
    )?;
    Ok(())
}

/// Set install state and launch version together; `None` clears the version
/// (used when the loader changes, so a failed reinstall can never launch the
/// previous loader's version under the new loader's name).
pub fn set_version_state(
    db: &Db,
    id: &str,
    state: &str,
    version_id: Option<&str>,
) -> AppResult<()> {
    db.conn().execute(
        "UPDATE instances SET install_state=?2, version_id=?3 WHERE id=?1",
        params![id, state, version_id],
    )?;
    Ok(())
}

pub fn set_optifine(db: &Db, id: &str, edition: Option<&str>) -> AppResult<()> {
    db.conn().execute(
        "UPDATE instances SET optifine=?2 WHERE id=?1",
        params![id, edition],
    )?;
    Ok(())
}

pub fn record_play(
    db: &Db,
    id: &str,
    started: i64,
    ended: i64,
    exit_code: Option<i32>,
) -> AppResult<()> {
    let conn = db.conn();
    conn.execute(
        "UPDATE instances SET last_played=?2, play_time_secs=play_time_secs+?3 WHERE id=?1",
        params![id, started, (ended - started).max(0)],
    )?;
    conn.execute(
        "INSERT INTO play_sessions(instance_id,started_at,ended_at,exit_code) VALUES(?1,?2,?3,?4)",
        params![id, started, ended, exit_code],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Copy / delete
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopyOptions {
    pub name: String,
    pub include_saves: bool,
    pub include_screenshots: bool,
    pub include_logs: bool,
}

/// Paths (relative to the game dir) that copy/export treat as "large or personal".
pub fn is_excluded(rel: &str, o: &CopyOptions) -> bool {
    let top = rel.split('/').next().unwrap_or("");
    (top == "saves" && !o.include_saves)
        || (top == "screenshots" && !o.include_screenshots)
        || ((top == "logs" || top == "crash-reports") && !o.include_logs)
}

pub fn copy(db: &Db, paths: &Paths, id: &str, o: &CopyOptions) -> AppResult<Instance> {
    let src = get(db, id)?;
    let name = o.name.trim();
    if name.is_empty() {
        return Err(AppError::invalid("请填写新实例名称"));
    }
    let dir_name = unique_dir_name(db, paths, name)?;
    let from = paths.game_dir(&src.dir_name);
    let to = paths.game_dir(&dir_name);
    // copy into a staging dir then rename, so a failed copy leaves nothing behind
    let staging = paths
        .instances_dir()
        .join(format!(".copy-{}", uuid::Uuid::new_v4().simple()));
    let result = (|| -> AppResult<()> {
        let staging_game = staging.join("minecraft");
        copy_tree(&from, &staging_game, &|rel| !is_excluded(rel, o))?;
        for sub in GAME_SUBDIRS {
            std::fs::create_dir_all(staging_game.join(sub))?;
        }
        if src.icon.as_deref() == Some("custom") {
            let p = paths.instance_dir(&src.dir_name).join("icon.png");
            if p.exists() {
                std::fs::copy(&p, staging.join("icon.png"))?;
            }
        }
        std::fs::rename(&staging, paths.instance_dir(&dir_name))?;
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(e);
    }
    debug_assert!(to.exists());
    let mut inst = src.clone();
    inst.id = uuid::Uuid::new_v4().simple().to_string();
    inst.name = name.into();
    inst.dir_name = dir_name;
    inst.favorite = false;
    inst.created_at = now();
    inst.last_played = None;
    inst.play_time_secs = 0;
    insert(db, &inst)?;
    // duplicate content records for files that were copied
    db.conn().execute(
        "INSERT INTO content(instance_id,kind,file_name,enabled,source,project_id,version_id,version_number,title,sha1,sha512,size,client_side,server_side,dependency_of,installed_at)
         SELECT ?2,kind,file_name,enabled,source,project_id,version_id,version_number,title,sha1,sha512,size,client_side,server_side,dependency_of,installed_at FROM content WHERE instance_id=?1",
        params![src.id, inst.id],
    )?;
    Ok(inst)
}

pub fn copy_tree(from: &Path, to: &Path, filter: &dyn Fn(&str) -> bool) -> AppResult<u64> {
    let mut n = 0;
    std::fs::create_dir_all(to)?;
    for entry in walkdir::WalkDir::new(from)
        .into_iter()
        .filter_map(|e| e.ok())
    {
        let Ok(rel) = entry.path().strip_prefix(from) else {
            continue;
        };
        let rel_s = rel.to_string_lossy().replace('\\', "/");
        if rel_s.is_empty() || !filter(&rel_s) {
            continue;
        }
        let dest = to.join(rel);
        if entry.file_type().is_dir() {
            std::fs::create_dir_all(&dest)?;
        } else if entry.file_type().is_file() {
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::copy(entry.path(), &dest)?;
            n += 1;
        }
    }
    Ok(n)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletePreview {
    pub path: String,
    pub size_bytes: u64,
    pub saves: usize,
    pub mods: usize,
    pub screenshots: usize,
    pub backups: usize,
}

pub fn dir_size(p: &Path) -> u64 {
    walkdir::WalkDir::new(p)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum()
}

fn count_entries(p: &Path) -> usize {
    std::fs::read_dir(p)
        .map(|r| r.filter_map(|e| e.ok()).count())
        .unwrap_or(0)
}

pub fn delete_preview(db: &Db, paths: &Paths, id: &str) -> AppResult<DeletePreview> {
    let inst = get(db, id)?;
    let dir = paths.instance_dir(&inst.dir_name);
    let game = paths.game_dir(&inst.dir_name);
    Ok(DeletePreview {
        path: dir.to_string_lossy().to_string(),
        size_bytes: dir_size(&dir),
        saves: count_entries(&game.join("saves")),
        mods: count_entries(&game.join("mods")),
        screenshots: count_entries(&game.join("screenshots")),
        backups: count_entries(&paths.backups_dir(&inst.dir_name)),
    })
}

/// Delete an instance directory. Only `<root>/instances/<dir_name>` is removed;
/// shared caches are never touched.
pub fn delete(db: &Db, paths: &Paths, id: &str) -> AppResult<()> {
    let inst = get(db, id)?;
    let dir = paths.instance_dir(&inst.dir_name);
    ensure_inside(&dir, &paths.instances_dir())?;
    if dir.exists() {
        // Move aside first so a partial failure doesn't leave a half-deleted instance
        // that still appears valid.
        let trash = paths.instances_dir().join(format!(".deleting-{}", inst.id));
        std::fs::rename(&dir, &trash).map_err(|e| {
            AppError::new("io", "无法删除实例目录，可能有文件正被其他程序占用").with_detail(e)
        })?;
        if let Err(e) = std::fs::remove_dir_all(&trash) {
            tracing::warn!("leftover trash dir {}: {e}", trash.display());
        }
    }
    db.conn()
        .execute("DELETE FROM instances WHERE id=?1", [id])?;
    Ok(())
}

pub fn ensure_inside(path: &Path, base: &Path) -> AppResult<()> {
    let ok = path.starts_with(base)
        && path != base
        && path.components().count() > base.components().count();
    if ok {
        Ok(())
    } else {
        Err(
            AppError::new("internal", "拒绝操作：目标路径不在预期目录内")
                .with_detail(path.display()),
        )
    }
}

/// Remove leftover staging/trash directories from interrupted operations.
pub fn cleanup_staging(paths: &Paths) {
    if let Ok(rd) = std::fs::read_dir(paths.instances_dir()) {
        for e in rd.filter_map(|e| e.ok()) {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with(".deleting-") || n.starts_with(".copy-") || n.starts_with(".import-") {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

pub fn game_dir(paths: &Paths, inst: &Instance) -> PathBuf {
    paths.game_dir(&inst.dir_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, Db, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("root"));
        paths.ensure().unwrap();
        (dir, Db::open_in_memory().unwrap(), paths)
    }

    fn new(name: &str) -> NewInstance {
        NewInstance {
            name: name.into(),
            mc_version: "1.21.1".into(),
            loader: "fabric".into(),
            loader_version: Some("0.16.0".into()),
            group: None,
            icon: None,
        }
    }

    #[test]
    fn same_version_instances_are_isolated() {
        let (_d, db, paths) = setup();
        let a = create(&db, &paths, &new("生存 A")).unwrap();
        let b = create(&db, &paths, &new("生存 A")).unwrap();
        assert_ne!(a.dir_name, b.dir_name, "duplicate names get distinct dirs");
        let ga = paths.game_dir(&a.dir_name);
        let gb = paths.game_dir(&b.dir_name);
        std::fs::write(ga.join("mods/only-a.jar"), b"a").unwrap();
        std::fs::write(ga.join("config/x.toml"), b"a=1").unwrap();
        std::fs::create_dir_all(ga.join("saves/World")).unwrap();
        assert!(!gb.join("mods/only-a.jar").exists());
        assert!(!gb.join("config/x.toml").exists());
        assert!(!gb.join("saves/World").exists());
        for s in GAME_SUBDIRS {
            assert!(gb.join(s).is_dir());
        }
    }

    #[test]
    fn copy_respects_options_and_delete_only_removes_instance() {
        let (_d, db, paths) = setup();
        let a = create(&db, &paths, &new("A")).unwrap();
        let ga = paths.game_dir(&a.dir_name);
        std::fs::write(ga.join("mods/m.jar"), b"m").unwrap();
        std::fs::create_dir_all(ga.join("saves/W")).unwrap();
        std::fs::write(ga.join("saves/W/level.dat"), b"l").unwrap();
        std::fs::write(ga.join("screenshots/s.png"), b"s").unwrap();
        let shared_lib = paths.libraries_dir().join("x.jar");
        std::fs::write(&shared_lib, b"lib").unwrap();

        let c = copy(
            &db,
            &paths,
            &a.id,
            &CopyOptions {
                name: "C".into(),
                include_saves: false,
                include_screenshots: false,
                include_logs: false,
            },
        )
        .unwrap();
        let gc = paths.game_dir(&c.dir_name);
        assert!(gc.join("mods/m.jar").exists());
        assert!(!gc.join("saves/W").exists());
        assert!(gc.join("saves").is_dir());
        assert!(!gc.join("screenshots/s.png").exists());
        // modifying the copy does not affect the source
        std::fs::write(gc.join("mods/m.jar"), b"changed").unwrap();
        assert_eq!(std::fs::read(ga.join("mods/m.jar")).unwrap(), b"m");

        let p = delete_preview(&db, &paths, &a.id).unwrap();
        assert_eq!(p.saves, 1);
        assert_eq!(p.mods, 1);
        delete(&db, &paths, &a.id).unwrap();
        assert!(!paths.instance_dir(&a.dir_name).exists());
        assert!(paths.instance_dir(&c.dir_name).exists());
        assert!(shared_lib.exists(), "shared cache untouched");
        assert!(get(&db, &a.id).is_err());
    }

    #[test]
    fn rename_group_favorite() {
        let (_d, db, paths) = setup();
        let a = create(&db, &paths, &new("A")).unwrap();
        let u = update(
            &db,
            &a.id,
            &InstancePatch {
                name: Some("新名字".into()),
                group: Some("整合包".into()),
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(u.name, "新名字");
        assert_eq!(u.dir_name, a.dir_name, "rename keeps the folder");
        assert_eq!(u.group.as_deref(), Some("整合包"));
        assert!(u.favorite);
        let u = update(
            &db,
            &a.id,
            &InstancePatch {
                group: Some("".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(u.group.is_none());
        assert!(
            update(
                &db,
                &a.id,
                &InstancePatch {
                    name: Some(" ".into()),
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn ensure_inside_guards() {
        let base = Path::new("/r/instances");
        assert!(ensure_inside(Path::new("/r/instances/a"), base).is_ok());
        assert!(ensure_inside(Path::new("/r/instances"), base).is_err());
        assert!(ensure_inside(Path::new("/r/shared"), base).is_err());
    }
}
