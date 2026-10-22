//! SQLite storage with forward-only migrations tracked by `PRAGMA user_version`.
//! Migrations never drop user data; new columns get defaults.

use crate::error::AppResult;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

pub struct Db {
    conn: Mutex<Connection>,
}

const MIGRATIONS: &[&str] = &[
    // v1: initial schema
    r#"
    CREATE TABLE instances (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        dir_name TEXT NOT NULL UNIQUE,
        mc_version TEXT NOT NULL,
        loader TEXT NOT NULL DEFAULT 'vanilla',
        loader_version TEXT,
        optifine TEXT,
        version_id TEXT,
        group_name TEXT,
        favorite INTEGER NOT NULL DEFAULT 0,
        icon TEXT,
        settings TEXT NOT NULL DEFAULT '{}',
        install_state TEXT NOT NULL DEFAULT 'pending',
        created_at INTEGER NOT NULL,
        last_played INTEGER,
        play_time_secs INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE content (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        file_name TEXT NOT NULL,
        enabled INTEGER NOT NULL DEFAULT 1,
        source TEXT NOT NULL DEFAULT 'local',
        project_id TEXT,
        version_id TEXT,
        version_number TEXT,
        title TEXT,
        sha1 TEXT,
        sha512 TEXT,
        size INTEGER,
        client_side TEXT,
        server_side TEXT,
        dependency_of TEXT,
        installed_at INTEGER NOT NULL,
        UNIQUE(instance_id, kind, file_name)
    );
    CREATE INDEX idx_content_instance ON content(instance_id);
    CREATE TABLE accounts (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        username TEXT NOT NULL,
        uuid TEXT NOT NULL,
        xuid TEXT,
        expires_at INTEGER,
        active INTEGER NOT NULL DEFAULT 0,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE jobs (
        id TEXT PRIMARY KEY,
        kind TEXT NOT NULL,
        title TEXT NOT NULL,
        params TEXT NOT NULL,
        state TEXT NOT NULL,
        error TEXT,
        instance_id TEXT,
        created_at INTEGER NOT NULL,
        updated_at INTEGER NOT NULL
    );
    CREATE TABLE servers (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        instance_id TEXT,
        name TEXT NOT NULL,
        address TEXT NOT NULL,
        created_at INTEGER NOT NULL
    );
    CREATE TABLE play_sessions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        instance_id TEXT NOT NULL,
        started_at INTEGER NOT NULL,
        ended_at INTEGER,
        exit_code INTEGER
    );
    "#,
    // v2: content history for rollback (previous file versions kept in instance backups)
    r#"
    CREATE TABLE content_history (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        instance_id TEXT NOT NULL REFERENCES instances(id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        project_id TEXT NOT NULL,
        file_name TEXT NOT NULL,
        backup_path TEXT NOT NULL,
        version_id TEXT,
        version_number TEXT,
        source TEXT NOT NULL,
        sha1 TEXT,
        sha512 TEXT,
        replaced_at INTEGER NOT NULL
    );
    "#,
    // v3: cheap change detection for content scans, separate from public metadata.
    r#"
    CREATE TABLE content_fingerprints (
        content_id INTEGER PRIMARY KEY REFERENCES content(id) ON DELETE CASCADE,
        size INTEGER NOT NULL,
        modified_ns TEXT NOT NULL
    );
    "#,
];

impl Db {
    pub fn open(path: &Path) -> AppResult<Self> {
        let conn = Connection::open(path)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> AppResult<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(conn: Connection) -> AppResult<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> AppResult<()> {
        let mut conn = self.conn();
        let current: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        for (i, sql) in MIGRATIONS.iter().enumerate() {
            let v = (i + 1) as i64;
            if v > current {
                let tx = conn.transaction()?;
                tx.execute_batch(sql)?;
                tx.pragma_update(None, "user_version", v)?;
                tx.commit()?;
                tracing::info!("database migrated to v{v}");
            }
        }
        Ok(())
    }

    pub fn schema_version(&self) -> AppResult<i64> {
        Ok(self
            .conn()
            .pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    pub fn conn(&self) -> MutexGuard<'_, Connection> {
        // A poisoned lock only means another thread panicked mid-query; SQLite itself
        // stays consistent thanks to transactions, so keep going.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get_setting(&self, key: &str) -> AppResult<Option<String>> {
        let conn = self.conn();
        let mut st = conn.prepare_cached("SELECT value FROM settings WHERE key=?1")?;
        let mut rows = st.query([key])?;
        Ok(match rows.next()? {
            Some(r) => Some(r.get(0)?),
            None => None,
        })
    }

    pub fn set_setting(&self, key: &str, value: &str) -> AppResult<()> {
        self.conn().execute(
            "INSERT INTO settings(key,value) VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            [key, value],
        )?;
        Ok(())
    }
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_apply_and_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.db");
        {
            let db = Db::open(&p).unwrap();
            assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
            db.set_setting("k", "v1").unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.get_setting("k").unwrap().as_deref(), Some("v1"));
        db.set_setting("k", "v2").unwrap();
        assert_eq!(db.get_setting("k").unwrap().as_deref(), Some("v2"));
    }

    #[test]
    fn migration_from_v2_preserves_content_and_fingerprint_cascades() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v2.db");
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..2] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 2).unwrap();
            conn.execute_batch("INSERT INTO instances(id,name,dir_name,mc_version,created_at) VALUES('i','I','I','1.21.1',0); INSERT INTO content(instance_id,kind,file_name,source,project_id,installed_at) VALUES('i','mod','a.jar','modrinth','p',0);").unwrap();
        }
        let db = Db::open(&path).unwrap();
        let (id, source, project): (i64, String, String) = db
            .conn()
            .query_row("SELECT id,source,project_id FROM content", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .unwrap();
        assert_eq!((source.as_str(), project.as_str()), ("modrinth", "p"));
        db.conn()
            .execute("INSERT INTO content_fingerprints VALUES(?1,3,'123')", [id])
            .unwrap();
        db.conn()
            .execute("DELETE FROM instances WHERE id='i'", [])
            .unwrap();
        let remaining: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM content_fingerprints", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn migration_from_v1_keeps_data() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("t.db");
        {
            let conn = Connection::open(&p).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO instances(id,name,dir_name,mc_version,created_at) VALUES('a','A','A','1.21.1',0)",
                [],
            )
            .unwrap();
        }
        let db = Db::open(&p).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        let n: i64 = db
            .conn()
            .query_row("SELECT COUNT(*) FROM instances", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1);
    }
}
