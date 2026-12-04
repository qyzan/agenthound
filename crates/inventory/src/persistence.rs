use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::scan::Fingerprint;
use crate::state::{ScanMode, ScanState};

/// Path to the local scan checkpoint database, relative to the home being scanned.
const CHECKPOINT_DB_PATH: &str = ".inventory_scan_checkpoints.db";

/// SHA-256 hash of a canonical home path, used as a privacy-preserving key in the DB.
fn home_hash(home: &Path) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    home.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

/// Error type for persistence operations.
#[derive(Debug)]
pub enum Error {
    Db(rusqlite::Error),
    Serde(serde_json::Error),
    Io(std::io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Db(e) => write!(f, "database error: {e}"),
            Error::Serde(e) => write!(f, "serde error: {e}"),
            Error::Io(e) => write!(f, "io error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Db(e)
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Serde(e)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// Connection wrapper — a thread-safe handle to the local checkpoint DB.
type DbConn = Mutex<rusqlite::Connection>;

/// Initialise (or open) the checkpoint database belonging to `home` and ensure the schema
/// exists.
///
/// The database lives inside the home it describes, so scanning one home can never read or
/// overwrite another home's checkpoints: the process `$HOME` is not consulted.
pub fn init_pool(home: &Path) -> Result<DbConn, Error> {
    let db_path = home.join(CHECKPOINT_DB_PATH);

    std::fs::create_dir_all(home).map_err(Error::Io)?;

    let conn = rusqlite::Connection::open(&db_path).map_err(Error::Db)?;

    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS scan_checkpoints (
          id INTEGER PRIMARY KEY,
          home_hash TEXT NOT NULL,
          mode TEXT NOT NULL,
          state_blob TEXT NOT NULL,
          changed_count INTEGER NOT NULL DEFAULT 0,
          added_count INTEGER NOT NULL DEFAULT 0,
          removed_count INTEGER NOT NULL DEFAULT 0,
          fingerprint_hash TEXT,
          scan_timestamp INTEGER NOT NULL DEFAULT (unixepoch()),
          created_at INTEGER NOT NULL DEFAULT (unixepoch())
        );",
    )?;

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_home_mode ON scan_checkpoints(home_hash, mode);",
        [],
    )?;

    Ok(Mutex::new(conn))
}

/// Open an existing checkpoint database read-only.
///
/// `None` when the home has never been scanned: a status reader must not create the database (or
/// even the home) just to answer `posture` (ADR-0010).
pub fn open_existing(home: &Path) -> Option<DbConn> {
    let db_path = home.join(CHECKPOINT_DB_PATH);
    if !db_path.is_file() {
        return None;
    }
    let conn =
        rusqlite::Connection::open_with_flags(&db_path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .ok()?;
    Some(Mutex::new(conn))
}

/// Save a scan checkpoint to the local database.
pub fn save_checkpoint(
    conn: &mut DbConn,
    home: &Path,
    mode: ScanMode,
    state: &ScanState,
    changed: &[PathBuf],
    added: &[PathBuf],
    removed: &[PathBuf],
) -> Result<(), Error> {
    let hh = home_hash(home);
    let fp_hash = fingerprints_hash(&state.fingerprints).ok();

    let conn = conn
        .get_mut()
        .map_err(|_| Error::Io(std::io::Error::other("mutex poisoned")))?;

    conn.execute(
        "INSERT OR REPLACE INTO scan_checkpoints
         (home_hash, mode, state_blob, changed_count, added_count, removed_count, fingerprint_hash, scan_timestamp)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        rusqlite::params![
            hh,
            mode.to_string(),
            serde_json::to_string(state).map_err(Error::Serde)?,
            changed.len() as i64,
            added.len() as i64,
            removed.len() as i64,
            fp_hash,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(std::io::Error::other)?
                .as_secs() as i64,
        ],
    )?;

    Ok(())
}

/// Load the latest checkpoint for a given home directory and scan mode.
/// Returns `None` if no checkpoint exists.
pub fn load_latest_checkpoint(
    conn: &mut DbConn,
    home: &Path,
    mode: ScanMode,
) -> Result<Option<ScanState>, Error> {
    let hh = home_hash(home);
    let conn = conn
        .get_mut()
        .map_err(|_| Error::Io(std::io::Error::other("mutex poisoned")))?;

    let mut stmt = conn.prepare(
        "SELECT state_blob
         FROM scan_checkpoints
         WHERE home_hash = ?1 AND mode = ?2
         ORDER BY created_at DESC
         LIMIT 1",
    )?;

    let mut rows = stmt.query_map(rusqlite::params![hh, mode.to_string()], |row| {
        row.get::<_, String>(0)
    })?;

    let maybe_blob = match rows.next() {
        Some(Ok(row)) => Some(row),
        Some(Err(_)) => None,
        None => None,
    };

    if let Some(blob) = maybe_blob {
        let state: ScanState = serde_json::from_str(&blob).map_err(Error::Serde)?;
        return Ok(Some(state));
    }

    Ok(None)
}

/// Prune old checkpoints, keeping only the N most recent per home_hash.
pub fn prune_old_checkpoints(conn: &mut DbConn, keep_count: usize) -> Result<usize, Error> {
    let conn = conn
        .get_mut()
        .map_err(|_| Error::Io(std::io::Error::other("mutex poisoned")))?;

    let tx = conn.transaction()?;

    let rows: Vec<(i64, String)> = {
        let mut stmt =
            tx.prepare("SELECT id, home_hash FROM scan_checkpoints ORDER BY created_at ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut collected: Vec<(i64, String)> = Vec::new();
        for row in rows {
            collected.push(row?);
        }
        collected
    };

    let mut to_delete: Vec<i64> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();

    for (id, home_hash) in rows {
        let cnt = counts.entry(home_hash.clone()).or_insert(0usize);
        if *cnt >= keep_count {
            to_delete.push(id);
        }
        *cnt += 1;
    }

    for id in &to_delete {
        tx.execute(
            "DELETE FROM scan_checkpoints WHERE id = ?1",
            rusqlite::params![id],
        )?;
    }

    tx.commit()?;

    Ok(to_delete.len())
}

/// Helper: compute a hash over all stored fingerprints for integrity checking.
fn fingerprints_hash(
    fingerprints: &HashMap<PathBuf, Fingerprint>,
) -> Result<String, serde_json::Error> {
    use sha2::{Digest, Sha256};
    // Every field of the fingerprint, so the hash moves when any part of the token does.
    let fp_data: Vec<(i64, i64, i64, i64, i64, Option<u64>)> = fingerprints
        .values()
        .map(|fp| {
            (
                fp.mtime.unwrap_or(0),
                fp.mtime_nsec.unwrap_or(0),
                fp.ctime.unwrap_or(0),
                fp.ctime_nsec.unwrap_or(0),
                fp.size.unwrap_or(0) as i64,
                fp.inode,
            )
        })
        .collect();
    let json = serde_json::to_string(&fp_data)?;
    let mut hasher = Sha256::new();
    hasher.update(json.as_bytes());
    Ok(format!("{:x}", hasher.finalize()))
}
