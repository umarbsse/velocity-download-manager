//! SQLite persistence for downloads, segment tables and settings.
//!
//! - WAL journal, `synchronous=FULL`: a committed checkpoint survives power loss.
//! - Each save is one transaction (download row + full segment table), so a
//!   crash never leaves a half-written segment table.
//! - Schema versions are tracked with `PRAGMA user_version`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension};
use vdm_engine::{DownloadState, Persist, Segment, Status};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("stored data is invalid: {0}")]
    Data(String),
    #[error("database failed its integrity check: {0}")]
    Corrupt(String),
    #[error("database schema version {0} is newer than this program supports")]
    TooNew(i64),
}

pub type Result<T> = std::result::Result<T, StoreError>;

const SCHEMA_VERSION: i64 = 3;

const MIGRATION_1: &str = "
CREATE TABLE downloads (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    url           TEXT NOT NULL,
    file_name     TEXT,
    dest_dir      TEXT NOT NULL,
    status        TEXT NOT NULL,
    total_size    INTEGER,
    downloaded    INTEGER NOT NULL DEFAULT 0,
    created_at    INTEGER NOT NULL,
    completed_at  INTEGER,
    final_path    TEXT,
    state_json    TEXT NOT NULL
);
CREATE INDEX downloads_status ON downloads(status);
CREATE INDEX downloads_created ON downloads(created_at);
CREATE TABLE segments (
    download_id INTEGER NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
    start       INTEGER NOT NULL,
    end_        INTEGER NOT NULL,
    pos         INTEGER NOT NULL,
    PRIMARY KEY (download_id, start)
) WITHOUT ROWID;
CREATE TABLE settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
) WITHOUT ROWID;
";

/// Site grabber projects: settings, latest run and its results (JSON documents
/// whose types live in `vdm-proto`).
const MIGRATION_2: &str = "
CREATE TABLE grabber_projects (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    project  TEXT NOT NULL,
    run      TEXT,
    files    TEXT
);
";

/// Duplicate detection without reading every download: the final address
/// (after redirects) gets its own column, and both addresses are indexed.
const MIGRATION_3: &str = "
ALTER TABLE downloads ADD COLUMN final_url TEXT;
UPDATE downloads SET final_url = json_extract(state_json, '$.final_url');
CREATE INDEX downloads_url ON downloads(url);
CREATE INDEX downloads_final_url ON downloads(final_url);
";

/// A stored grabber project (JSON columns).
#[derive(Debug, Clone, PartialEq)]
pub struct GrabberRow {
    pub id: i64,
    pub project: String,
    pub run: Option<String>,
    pub files: Option<String>,
}

pub struct Store {
    conn: Mutex<Connection>,
    path: Option<PathBuf>,
}

fn to_i64(v: u64) -> Result<i64> {
    i64::try_from(v).map_err(|_| StoreError::Data(format!("value {v} out of range")))
}

fn to_u64(v: i64) -> Result<u64> {
    u64::try_from(v).map_err(|_| StoreError::Data(format!("negative value {v}")))
}

impl Store {
    /// Open (creating if needed) the database at `path`.
    pub fn open(path: &Path) -> Result<Store> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Data(e.to_string()))?;
        }
        let conn = Connection::open(path)?;
        Self::init(conn, Some(path.to_path_buf()))
    }

    pub fn open_in_memory() -> Result<Store> {
        Self::init(Connection::open_in_memory()?, None)
    }

    fn init(conn: Connection, path: Option<PathBuf>) -> Result<Store> {
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" {
            return Err(StoreError::Corrupt(check));
        }
        let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::TooNew(version));
        }
        if version < 1 {
            conn.execute_batch(&format!(
                "BEGIN; {MIGRATION_1} PRAGMA user_version = 1; COMMIT;"
            ))?;
        }
        if version < 2 {
            conn.execute_batch(&format!(
                "BEGIN; {MIGRATION_2} PRAGMA user_version = 2; COMMIT;"
            ))?;
        }
        if version < 3 {
            conn.execute_batch(&format!(
                "BEGIN; {MIGRATION_3} PRAGMA user_version = 3; COMMIT;"
            ))?;
        }
        Ok(Store {
            conn: Mutex::new(conn),
            path,
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Insert a new download and assign its id.
    pub fn insert(&self, st: &mut DownloadState) -> Result<i64> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO downloads (url, dest_dir, status, created_at, state_json) VALUES (?1, ?2, ?3, ?4, '{}')",
            params![st.request.url, st.dest_dir.to_string_lossy(), st.status.as_str(), st.created_at],
        )?;
        st.id = tx.last_insert_rowid();
        write_state(&tx, st)?;
        tx.commit()?;
        Ok(st.id)
    }

    /// Save the full state in one transaction. The download must exist.
    pub fn save(&self, st: &DownloadState) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        write_state(&tx, st)?;
        tx.commit()?;
        Ok(())
    }

    pub fn load(&self, id: i64) -> Result<Option<DownloadState>> {
        let conn = self.conn();
        let json: Option<String> = conn
            .query_row(
                "SELECT state_json FROM downloads WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(json) = json else { return Ok(None) };
        let mut st: DownloadState =
            serde_json::from_str(&json).map_err(|e| StoreError::Data(e.to_string()))?;
        st.id = id;
        st.segments = read_segments(&conn, id)?;
        Ok(Some(st))
    }

    /// All downloads, newest first (two queries, whatever the count).
    pub fn list(&self) -> Result<Vec<DownloadState>> {
        let conn = self.conn();
        let mut segs: std::collections::HashMap<i64, Vec<Segment>> =
            std::collections::HashMap::new();
        {
            let mut stmt = conn.prepare(
                "SELECT download_id, start, end_, pos FROM segments ORDER BY download_id, start",
            )?;
            let mut rows = stmt.query([])?;
            while let Some(r) = rows.next()? {
                let id: i64 = r.get(0)?;
                segs.entry(id)
                    .or_default()
                    .push(segment(r.get(1)?, r.get(2)?, r.get(3)?)?);
            }
        }
        let mut stmt =
            conn.prepare("SELECT id, state_json FROM downloads ORDER BY created_at DESC, id DESC")?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let json: String = r.get(1)?;
            let mut st: DownloadState =
                serde_json::from_str(&json).map_err(|e| StoreError::Data(e.to_string()))?;
            st.id = id;
            st.segments = segs.remove(&id).unwrap_or_default();
            out.push(st);
        }
        Ok(out)
    }

    /// The newest download whose address or final address (after
    /// redirects) is `url`.
    pub fn find_by_url(&self, url: &str) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT id FROM downloads WHERE url = ?1 OR final_url = ?1
                 ORDER BY created_at DESC, id DESC LIMIT 1",
                [url],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn delete(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM downloads WHERE id = ?1", [id])?
            > 0)
    }

    /// Downloads that were running when the program last stopped (crash, power
    /// loss, or exit). They are marked `Paused` and returned so the caller can
    /// resume them.
    pub fn recover_interrupted(&self) -> Result<Vec<DownloadState>> {
        let ids: Vec<i64> = {
            let conn = self.conn();
            let mut stmt =
                conn.prepare("SELECT id FROM downloads WHERE status = 'downloading' ORDER BY id")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut out = Vec::new();
        for id in ids {
            if let Some(mut st) = self.load(id)? {
                st.status = Status::Paused;
                self.save(&st)?;
                out.push(st);
            }
        }
        Ok(out)
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
    /// New grabber project; returns its id.
    pub fn grabber_insert(&self, project: &str) -> Result<i64> {
        let c = self.conn();
        c.execute(
            "INSERT INTO grabber_projects (project) VALUES (?1)",
            [project],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Update a project's settings; false if it does not exist.
    pub fn grabber_update(&self, id: i64, project: &str) -> Result<bool> {
        Ok(self.conn().execute(
            "UPDATE grabber_projects SET project = ?2 WHERE id = ?1",
            params![id, project],
        )? == 1)
    }

    /// Record a project's latest run and its results.
    pub fn grabber_save_run(&self, id: i64, run: &str, files: &str) -> Result<()> {
        self.conn().execute(
            "UPDATE grabber_projects SET run = ?2, files = ?3 WHERE id = ?1",
            params![id, run, files],
        )?;
        Ok(())
    }

    pub fn grabber_list(&self) -> Result<Vec<GrabberRow>> {
        let c = self.conn();
        let mut q =
            c.prepare("SELECT id, project, run, files FROM grabber_projects ORDER BY id")?;
        let rows = q.query_map([], |r| {
            Ok(GrabberRow {
                id: r.get(0)?,
                project: r.get(1)?,
                run: r.get(2)?,
                files: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn grabber_delete(&self, id: i64) -> Result<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM grabber_projects WHERE id = ?1", [id])?
            == 1)
    }
}

fn write_state(tx: &rusqlite::Transaction<'_>, st: &DownloadState) -> Result<()> {
    let mut meta = st.clone();
    meta.segments.clear();
    let json = serde_json::to_string(&meta).map_err(|e| StoreError::Data(e.to_string()))?;
    let total = st.total_size.map(to_i64).transpose()?;
    let n = tx.execute(
        "UPDATE downloads SET url = ?2, file_name = ?3, dest_dir = ?4, status = ?5, total_size = ?6,
             downloaded = ?7, completed_at = ?8, final_path = ?9, state_json = ?10, final_url = ?11
         WHERE id = ?1",
        params![
            st.id,
            st.request.url,
            st.file_name,
            st.dest_dir.to_string_lossy(),
            st.status.as_str(),
            total,
            to_i64(st.downloaded())?,
            st.completed_at,
            st.final_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
            json,
            st.final_url,
        ],
    )?;
    if n == 0 {
        return Err(StoreError::Data(format!(
            "download {} does not exist",
            st.id
        )));
    }
    tx.execute("DELETE FROM segments WHERE download_id = ?1", [st.id])?;
    let mut ins = tx.prepare_cached(
        "INSERT INTO segments (download_id, start, end_, pos) VALUES (?1, ?2, ?3, ?4)",
    )?;
    for s in &st.segments {
        // UNKNOWN_END (u64::MAX) does not fit in SQLite INTEGER; store as -1.
        let end = if s.end == u64::MAX {
            -1
        } else {
            to_i64(s.end)?
        };
        ins.execute(params![st.id, to_i64(s.start)?, end, to_i64(s.pos)?])?;
    }
    Ok(())
}

fn read_segments(conn: &Connection, id: i64) -> Result<Vec<Segment>> {
    let mut stmt = conn.prepare_cached(
        "SELECT start, end_, pos FROM segments WHERE download_id = ?1 ORDER BY start",
    )?;
    let rows = stmt.query_map([id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (start, end, pos) = row?;
        out.push(segment(start, end, pos)?);
    }
    Ok(out)
}

fn segment(start: i64, end: i64, pos: i64) -> Result<Segment> {
    Ok(Segment {
        start: to_u64(start)?,
        end: if end == -1 { u64::MAX } else { to_u64(end)? },
        pos: to_u64(pos)?,
    })
}

impl Persist for Store {
    fn save(&self, state: &DownloadState) -> std::result::Result<(), String> {
        Store::save(self, state).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vdm_engine::{Checksum, DownloadError};

    fn sample() -> DownloadState {
        let mut st = DownloadState::new("https://example.test/a.zip", r"C:\Downloads");
        st.file_name = Some("a.zip".into());
        st.total_size = Some(10_000_000_000); // > 4 GiB
        st.resumable = true;
        st.segments = vec![
            Segment {
                start: 0,
                end: 5_000_000_000,
                pos: 4_000_000_000,
            },
            Segment {
                start: 5_000_000_000,
                end: 10_000_000_000,
                pos: 5_000_000_100,
            },
        ];
        st.request.password = Some("secret".into());
        st.checksum = Checksum::parse(&"a".repeat(64));
        st
    }

    #[test]
    fn insert_load_round_trip_without_password() {
        let s = Store::open_in_memory().unwrap();
        let mut st = sample();
        let id = s.insert(&mut st).unwrap();
        assert!(id > 0);
        let got = s.load(id).unwrap().unwrap();
        let mut expect = st.clone();
        expect.request.password = None; // never persisted
        assert_eq!(got, expect);
        assert_eq!(got.downloaded(), 4_000_000_100);
    }

    #[test]
    fn save_replaces_segment_table_atomically() {
        let s = Store::open_in_memory().unwrap();
        let mut st = sample();
        s.insert(&mut st).unwrap();
        st.segments = vec![Segment {
            start: 0,
            end: 10_000_000_000,
            pos: 10_000_000_000,
        }];
        st.status = Status::Failed;
        st.error = Some(DownloadError::RemoteChanged);
        s.save(&st).unwrap();
        let got = s.load(st.id).unwrap().unwrap();
        assert_eq!(got.segments.len(), 1);
        assert_eq!(got.error, Some(DownloadError::RemoteChanged));
    }

    #[test]
    fn unknown_length_segment_round_trips() {
        let s = Store::open_in_memory().unwrap();
        let mut st = sample();
        st.total_size = None;
        st.segments = vec![Segment {
            start: 0,
            end: u64::MAX,
            pos: 123,
        }];
        s.insert(&mut st).unwrap();
        assert_eq!(s.load(st.id).unwrap().unwrap().segments, st.segments);
    }

    #[test]
    fn save_of_missing_download_fails() {
        let s = Store::open_in_memory().unwrap();
        let mut st = sample();
        st.id = 999;
        assert!(s.save(&st).is_err());
    }

    #[test]
    fn list_delete_and_settings() {
        let s = Store::open_in_memory().unwrap();
        let mut a = sample();
        let mut b = sample();
        b.created_at += 10;
        s.insert(&mut a).unwrap();
        s.insert(&mut b).unwrap();
        let l = s.list().unwrap();
        assert_eq!(l.iter().map(|x| x.id).collect::<Vec<_>>(), vec![b.id, a.id]);
        assert!(s.delete(a.id).unwrap());
        assert!(!s.delete(a.id).unwrap());
        assert_eq!(s.list().unwrap().len(), 1);
        assert_eq!(s.get_setting("k").unwrap(), None);
        s.set_setting("k", "1").unwrap();
        s.set_setting("k", "2").unwrap();
        assert_eq!(s.get_setting("k").unwrap().as_deref(), Some("2"));
    }

    #[test]
    fn data_survives_reopen_and_interrupted_downloads_are_recovered() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("sub").join("v.db");
        let id = {
            let s = Store::open(&p).unwrap();
            let mut st = sample();
            st.status = Status::Downloading;
            s.insert(&mut st).unwrap()
        };
        let s = Store::open(&p).unwrap();
        let rec = s.recover_interrupted().unwrap();
        assert_eq!(rec.len(), 1);
        assert_eq!(rec[0].id, id);
        assert_eq!(rec[0].status, Status::Paused);
        assert_eq!(s.load(id).unwrap().unwrap().status, Status::Paused);
        assert!(s.recover_interrupted().unwrap().is_empty());
    }

    #[test]
    fn corrupt_database_is_detected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("bad.db");
        std::fs::write(
            &p,
            b"this is not a sqlite database, just garbage bytes......",
        )
        .unwrap();
        assert!(Store::open(&p).is_err());
    }

    #[test]
    fn grabber_projects_round_trip_and_v1_databases_upgrade() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("v1.db");
        {
            // A version 1 database (before the grabber existed).
            let c = Connection::open(&p).unwrap();
            c.execute_batch(&format!("{MIGRATION_1} PRAGMA user_version = 1;"))
                .unwrap();
        }
        let s = Store::open(&p).unwrap();
        let id = s.grabber_insert("{\"name\":\"a\"}").unwrap();
        assert!(s.grabber_update(id, "{\"name\":\"b\"}").unwrap());
        assert!(!s.grabber_update(id + 1, "{}").unwrap());
        s.grabber_save_run(id, "{\"state\":\"ready\"}", "[]")
            .unwrap();
        drop(s);
        let s = Store::open(&p).unwrap();
        assert_eq!(
            s.grabber_list().unwrap(),
            [GrabberRow {
                id,
                project: "{\"name\":\"b\"}".into(),
                run: Some("{\"state\":\"ready\"}".into()),
                files: Some("[]".into()),
            }]
        );
        assert!(s.grabber_delete(id).unwrap());
        assert!(s.grabber_list().unwrap().is_empty());
    }

    #[test]
    fn duplicates_are_found_by_address_and_final_address_after_upgrade() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("v2.db");
        {
            // A version 2 database holding a redirected download.
            let c = Connection::open(&p).unwrap();
            c.execute_batch(&format!(
                "{MIGRATION_1} {MIGRATION_2} PRAGMA user_version = 2;"
            ))
            .unwrap();
            let mut st = DownloadState::new("https://h.test/get?id=1", d.path());
            st.final_url = Some("https://cdn.test/file.zip".into());
            let json = serde_json::to_string(&st).unwrap();
            c.execute(
                "INSERT INTO downloads (url, dest_dir, status, created_at, state_json)
                 VALUES (?1, 'C:\\x', 'completed', 1, ?2)",
                params![st.request.url, json],
            )
            .unwrap();
        }
        let s = Store::open(&p).unwrap();
        assert_eq!(s.find_by_url("https://h.test/get?id=1").unwrap(), Some(1));
        assert_eq!(s.find_by_url("https://cdn.test/file.zip").unwrap(), Some(1));
        assert_eq!(s.find_by_url("https://cdn.test/other.zip").unwrap(), None);
        // New and updated downloads keep the column current.
        let mut st = DownloadState::new("https://h.test/b", d.path());
        let id = s.insert(&mut st).unwrap();
        assert_eq!(s.find_by_url("https://h.test/b").unwrap(), Some(id));
        st.final_url = Some("https://cdn.test/b.zip".into());
        s.save(&st).unwrap();
        assert_eq!(s.find_by_url("https://cdn.test/b.zip").unwrap(), Some(id));
    }

    #[test]
    fn newer_schema_is_refused() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("new.db");
        {
            let c = Connection::open(&p).unwrap();
            c.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(matches!(Store::open(&p), Err(StoreError::TooNew(99))));
    }
}
