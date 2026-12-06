//! SQLite event store — ARCHITECTURE §8, detection-spec §1.2.
//!
//! One append-only `events` table in WAL mode, a single writer connection, retention
//! classes, a 512 MB FIFO cap, a redaction assertion on every write, and `log.tamper`
//! emission when the chain breaks.

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

use crate::event::{
    Chain, ChainError, ChainIssue, Event, EventId, EventKind, Fidelity, Replay, Sensor, canonical,
    replay_with_evicted,
};

const DEFAULT_CAP_BYTES: u64 = 512 * 1024 * 1024;

/// `0700` on the directory the store lives in: nothing another account can read or list.
fn tighten_dir(dir: &Path) {
    use std::os::unix::fs::PermissionsExt;
    if dir.is_dir() {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
}

/// `0600` on the store and the sidecars SQLite creates lazily next to it (T-161).
fn tighten_store_files(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut targets: Vec<PathBuf> = vec![path.to_path_buf()];
    for suffix in ["-wal", "-shm"] {
        let mut os = path.as_os_str().to_os_string();
        os.push(suffix);
        targets.push(PathBuf::from(os));
    }
    for target in targets {
        if target.exists() {
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(0o600));
        }
    }
}

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Chain(ChainError),
    Encode(serde_json::Error),
    RedactionFailure,
    /// An allowlist add without a value or a reason (§6.1).
    MissingField,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sqlite(e) => write!(f, "sqlite: {e}"),
            Self::Chain(e) => write!(f, "chain: {e}"),
            Self::Encode(e) => write!(f, "encode: {e}"),
            Self::RedactionFailure => {
                write!(f, "redaction failure: stored value matches a known secret")
            }
            Self::MissingField => write!(f, "an allowlist entry needs a value and a reason"),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sqlite(e) => Some(e),
            Self::Chain(e) => Some(e),
            Self::Encode(e) => Some(e),
            _ => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sqlite(e)
    }
}
impl From<ChainError> for StoreError {
    fn from(e: ChainError) -> Self {
        Self::Chain(e)
    }
}
impl From<serde_json::Error> for StoreError {
    fn from(e: serde_json::Error) -> Self {
        Self::Encode(e)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetentionClass {
    Incident,
    D1D2,
    D3D4,
    RawFileRead,
}

impl RetentionClass {
    pub fn days(self) -> i64 {
        match self {
            Self::Incident => 90,
            Self::D1D2 => 30,
            Self::D3D4 => 7,
            Self::RawFileRead => 1,
        }
    }
}

/// What one retention pass removed, and when the next row falls due (T-190).
///
/// `next_due` is the unix second at which the first surviving row or incident passes its
/// window, so the daemon can sleep until then instead of pruning on a tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub events: usize,
    pub incidents: usize,
    pub triage: usize,
    pub next_due: Option<i64>,
}

impl PruneReport {
    pub fn rows(&self) -> usize {
        self.events + self.incidents + self.triage
    }
}

/// The window a class keeps, as `storage.retention.*` overrides it (T-190).
fn window(retention: &BTreeMap<String, i64>, class: RetentionClass) -> i64 {
    let key = match class {
        RetentionClass::Incident => "incident",
        RetentionClass::D1D2 => "d1d2",
        RetentionClass::D3D4 => "d3d4",
        RetentionClass::RawFileRead => "raw_file_read",
    };
    retention.get(key).copied().unwrap_or(class.days()).max(0)
}

/// The earliest expiry this pass has seen, so the caller learns when the next row falls due.
fn note_due(due: &mut Option<i64>, expiry: i64) {
    *due = Some(due.map_or(expiry, |current| current.min(expiry)));
}

/// One incident's triage: acknowledged by the user, and snoozed until a unix second.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Triage {
    pub acknowledged: bool,
    pub snoozed_until: Option<i64>,
}

/// One stored finding: the incident as it was when the rule fired (T-163).
///
/// ARCHITECTURE §8 keeps derived `incidents` for 90 days. The row exists so the alert and the
/// timeline share one id, and so an incident outlives the evidence rows a cap eviction removes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Incident {
    pub incident_id: String,
    pub rule: String,
    pub tier: String,
    pub severity: String,
    pub score: i64,
    pub title: String,
    /// Event ids, in the order the rule cited them.
    pub evidence: Vec<String>,
    pub created_ts: String,
    /// §6.1: the finding is about something the user allowed, so it was kept as evidence and not
    /// delivered (T-220).
    pub allowlisted: bool,
    /// §6: every rule that merged into this card, oldest first (T-223). One entry until a second
    /// rule's firing lands in the same episode; the first one is `rule`.
    pub rules: Vec<String>,
}

/// §6.1's allowlist entry (T-220): what the user allowed, why, who allowed it and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllowEntry {
    pub entry_id: String,
    /// `destination` or `path`.
    pub kind: String,
    /// The canonical origin of a destination, or an absolute path.
    pub value: String,
    pub reason: String,
    pub who: String,
    pub created_ts: String,
    /// Set when the entry was removed: the row stays, the decision stops applying.
    pub removed_ts: Option<String>,
}

/// §6's snooze (T-222): a rule or a project silenced until a unix second. Unlike an allowlist
/// entry it is not a decision about a destination, so it carries no removal: it lapses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnoozeEntry {
    pub entry_id: String,
    /// `rule` or `project`.
    pub scope: String,
    /// The rule id, or the project root.
    pub value: String,
    /// Why it was muted: §6 shows every mute with its reason.
    pub reason: String,
    pub who: String,
    pub created_ts: String,
    /// The unix second it lapses. Nothing has to end it — the clock does.
    pub until: i64,
}

pub struct Store {
    path: PathBuf,
    conn: Mutex<Connection>,
    secrets: Mutex<Vec<String>>,
    chain: Mutex<Chain>,
    max_bytes: Mutex<u64>,
}

impl Store {
    // ---- constructors ----
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with_secrets(path, Vec::new())
    }

    pub fn open_with_secrets(
        path: impl AsRef<Path>,
        secrets: Vec<String>,
    ) -> Result<Self, StoreError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
            // A pre-existing looser directory is tightened, not trusted (T-161): the store holds
            // every command line this machine ran under an agent, which can carry tokens
            // (`docs/threat-model.md` §3 A3).
            tighten_dir(parent);
        }
        let conn = Connection::open(&path)?;
        // A FIFO cap has to hand pages back to the filesystem without rewriting the
        // whole file; `incremental_vacuum` does that per eviction (see enforce_cap).
        // Set before the first write so a new file gets it without a VACUUM.
        conn.execute_batch("PRAGMA auto_vacuum=INCREMENTAL;")?;
        conn.execute_batch("PRAGMA journal_mode=WAL;")?;
        conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS events (\
                id TEXT PRIMARY KEY,\
                prev TEXT,\
                mono INTEGER NOT NULL,\
                ts TEXT NOT NULL,\
                payload TEXT NOT NULL,\
                class_days INTEGER NOT NULL DEFAULT 0\
             );",
        )?;
        conn.execute_batch("CREATE INDEX IF NOT EXISTS idx_events_ts ON events(ts);")?;
        // `class_days` arrived with T-100 so the FIFO cap can age rows per retention
        // class; a store written before that needs the column and its values.
        let has_class: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('events') WHERE name = 'class_days'",
            [],
            |r| r.get(0),
        )?;
        if has_class == 0 {
            conn.execute_batch(
                "ALTER TABLE events ADD COLUMN class_days INTEGER NOT NULL DEFAULT 0;",
            )?;
            backfill_class_days(&conn)?;
        }
        conn.execute_batch(
            // `rowid` is implicit in every index, so this orders (class_days, rowid).
            "CREATE INDEX IF NOT EXISTS idx_events_evict ON events(class_days);",
        )?;
        // A cap eviction removes rows from the middle of the chain. Their ids are kept
        // so `verify` can tell a trim from tampering (T-124).
        conn.execute_batch("CREATE TABLE IF NOT EXISTS evicted_events (id TEXT PRIMARY KEY);")?;
        // After the first write, because SQLite creates `-wal`/`-shm` lazily on the first
        // transaction and they inherit the process umask rather than the store's mode (T-161).
        tighten_store_files(&path);
        // Triage is a decision the user made about an incident, not a fact about this process:
        // it lives with the events so a restart shows what was already acknowledged or snoozed
        // (T-148). `snoozed_until` is a unix second, `NULL` when the incident is not snoozed.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS triage (\
                incident_id TEXT PRIMARY KEY,\
                acknowledged INTEGER NOT NULL DEFAULT 0,\
                snoozed_until INTEGER\
             );",
        )?;
        // A finding is a fact about the past, so the incident is stored when it is spooled
        // instead of being re-derived from events eviction may remove (T-163). `evidence` is a
        // JSON array of event ids; `created_ts` is RFC 3339 like every other timestamp.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS incidents (\
                incident_id TEXT PRIMARY KEY,\
                rule TEXT NOT NULL,\
                tier TEXT NOT NULL,\
                severity TEXT NOT NULL,\
                score INTEGER NOT NULL,\
                title TEXT NOT NULL,\
                evidence TEXT NOT NULL,\
                created_ts TEXT NOT NULL,\
                allowlisted INTEGER NOT NULL DEFAULT 0,\
                rules TEXT NOT NULL DEFAULT '[]'\
             );",
        )?;
        // `allowlisted` arrived with T-220 so a finding the allowlist stopped still says so when
        // it is read back; a store written before that needs the column.
        let has_allowlisted: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('incidents') WHERE name = 'allowlisted'",
            [],
            |r| r.get(0),
        )?;
        // `rules` arrived with T-223: a card that merged a second rule keeps the list of what
        // made it, so the timeline can name both without re-deriving anything.
        let has_rules: i64 = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('incidents') WHERE name = 'rules'",
            [],
            |row| row.get(0),
        )?;
        if has_rules == 0 {
            conn.execute_batch(
                "ALTER TABLE incidents ADD COLUMN rules TEXT NOT NULL DEFAULT '[]';",
            )?;
        }
        if has_allowlisted == 0 {
            conn.execute_batch(
                "ALTER TABLE incidents ADD COLUMN allowlisted INTEGER NOT NULL DEFAULT 0;",
            )?;
        }
        // §2's first-seen table: the destinations this host reached in the last 30 days, so a
        // row can say whether its endpoint was new. `meta` holds when the table started
        // observing, which is what keeps every domain "new" on day one.
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS destinations (\
                host TEXT PRIMARY KEY,\
                first_seen INTEGER NOT NULL,\
                last_seen INTEGER NOT NULL\
             );",
        )?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS meta (\
                key TEXT PRIMARY KEY,\
                value TEXT NOT NULL\
             );",
        )?;
        // The pragma above only takes effect on a new file; an existing store has to
        // be rewritten once to switch it to incremental auto-vacuum.
        let auto_vacuum: i64 = conn.query_row("PRAGMA auto_vacuum", [], |r| r.get(0))?;
        if auto_vacuum != 2 {
            conn.execute_batch("VACUUM;")?;
        }

        // resume chain from the last row only
        let mut chain = Chain::new();
        if let Ok(payload) = conn.query_row(
            "SELECT payload FROM events ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get::<_, String>(0),
        ) && let Ok(ev) = serde_json::from_str::<Event>(&payload)
            && let Ok(c) = Chain::after(&ev)
        {
            chain = c;
        }

        Ok(Self {
            path,
            conn: Mutex::new(conn),
            secrets: Mutex::new(secrets),
            chain: Mutex::new(chain),
            max_bytes: Mutex::new(DEFAULT_CAP_BYTES),
        })
    }
    pub fn open_with_capacity(path: impl AsRef<Path>, max_bytes: u64) -> Result<Self, StoreError> {
        let s = Self::open(path)?;
        *s.max_bytes.lock().unwrap() = max_bytes;
        Ok(s)
    }

    // ---- secrets ----
    pub fn set_secrets(&self, secrets: Vec<String>) {
        *self.secrets.lock().unwrap() = secrets;
    }

    pub fn max_bytes(&self) -> u64 {
        *self.max_bytes.lock().unwrap()
    }
    pub fn set_max_bytes(&self, v: u64) {
        *self.max_bytes.lock().unwrap() = v;
    }

    // ---- redaction ----
    pub fn assert_redacted(&self, event: &Event) -> Result<(), StoreError> {
        let secrets = self.secrets.lock().unwrap();
        if redaction_violation(event, &secrets) {
            return Err(StoreError::RedactionFailure);
        }
        Ok(())
    }

    // ---- append family ----
    pub fn append(&self, event: &Event) -> Result<EventId, StoreError> {
        self.assert_redacted(event)?;

        let mut to_store = event.clone();
        let mut chain = self.chain.lock().unwrap();
        if to_store.id.is_none() {
            to_store = chain.seal(to_store)?;
        } else if to_store.prev.is_none() {
            // Genesis is only ever ours. `Chain::after` cannot enforce this: it is also
            // how `open` resumes a store whose last row *is* our genesis, so the rule
            // belongs to the only place that takes a head from outside.
            return Err(ChainError::SealedWithoutPrev.into());
        } else {
            *chain = Chain::after(&to_store)?;
        }
        let id = to_store.id.clone().unwrap();
        drop(chain);

        let conn = self.conn.lock().unwrap();
        Self::insert_sealed_row(&conn, &to_store)?;
        drop(conn);

        self.enforce_cap()?;
        Ok(id)
    }

    /// The `events` INSERT, shared by `append` and `add_allow_audited` so a sealed row is written
    /// the same way alone or inside a transaction (T-265).
    fn insert_sealed_row(conn: &Connection, sealed: &Event) -> Result<(), StoreError> {
        let Some(id) = sealed.id.as_ref() else {
            return Err(ChainError::Unsealed.into());
        };
        let prev = sealed.prev.as_ref().map(|e| e.as_str().to_string());
        let payload = canonical(sealed, true)?;
        let mono = sealed.mono as i64;
        let ts = sealed.ts.clone();
        let class_days = Self::retention_class(sealed).days();
        conn.execute(
            "INSERT INTO events (id, prev, mono, ts, payload, class_days) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id.as_str(), prev, mono, ts, payload, class_days],
        )?;
        Ok(())
    }

    // aliases returning id

    // ---- void-returning aliases (for tests using `?` in ()-returning fns) ----

    // ---- read family ----
    pub fn read_all(&self) -> Result<Vec<Event>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT payload FROM events ORDER BY rowid ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for r in rows {
            let payload = r?;
            let ev: Event = serde_json::from_str(&payload)?;
            out.push(ev);
        }
        Ok(out)
    }

    pub fn get(&self, id: &str) -> Result<Option<Event>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT payload FROM events WHERE id = ?1")?;
        let mut rows = stmt.query(params![id])?;
        if let Some(row) = rows.next()? {
            let payload: String = row.get(0)?;
            let ev: Event = serde_json::from_str(&payload)?;
            Ok(Some(ev))
        } else {
            Ok(None)
        }
    }

    /// The `mono` of the last stored event, if any. A writer that just started needs it to keep
    /// its own clock above the chain's head (T-145); a fresh store has none.
    pub fn head_mono(&self) -> Option<u64> {
        self.chain.lock().unwrap().last_mono()
    }

    /// What the user decided about one incident, or `None` before any decision (T-148).
    pub fn triage(&self, incident_id: &str) -> Result<Option<Triage>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT acknowledged, snoozed_until FROM triage WHERE incident_id = ?1")?;
        let mut rows = stmt.query(params![incident_id])?;
        match rows.next()? {
            Some(row) => Ok(Some(Triage {
                acknowledged: row.get::<_, i64>(0)? != 0,
                snoozed_until: row.get(1)?,
            })),
            None => Ok(None),
        }
    }

    /// Mark one incident acknowledged without touching its snooze window.
    pub fn acknowledge(&self, incident_id: &str) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO triage (incident_id, acknowledged) VALUES (?1, 1)\
             ON CONFLICT(incident_id) DO UPDATE SET acknowledged = 1",
            params![incident_id],
        )?;
        Ok(())
    }

    /// Snooze one incident until `until` (unix seconds) without touching its acknowledgement.
    pub fn snooze(&self, incident_id: &str, until: i64) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO triage (incident_id, snoozed_until) VALUES (?1, ?2)\
             ON CONFLICT(incident_id) DO UPDATE SET snoozed_until = excluded.snoozed_until",
            params![incident_id, until],
        )?;
        Ok(())
    }

    pub fn count(&self) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM events", [], |r| r.get(0))?;
        Ok(n as usize)
    }

    // ---- incidents (T-163) ----

    /// Record one incident as the daemon spooled it.
    ///
    /// The id is the alert envelope's `incident_id`, so a restart that re-detects the same
    /// firing is the same row rather than a duplicate.
    pub fn record_incident(&self, incident: &Incident) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        let evidence = serde_json::to_string(&incident.evidence)?;
        conn.execute(
            "INSERT OR IGNORE INTO incidents \
             (incident_id, rule, tier, severity, score, title, evidence, created_ts, allowlisted, \
              rules) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                incident.incident_id,
                incident.rule,
                incident.tier,
                incident.severity,
                incident.score,
                incident.title,
                evidence,
                incident.created_ts,
                incident.allowlisted,
                serde_json::to_string(&incident.rules)?
            ],
        )?;
        Ok(())
    }

    /// §6: a second rule's firing landed in an incident that is already on the timeline (T-223).
    /// The row keeps its id — that is what the alert and the card are keyed on — and grows the
    /// evidence and the rules that made it, so one story stays one row.
    pub fn extend_incident(
        &self,
        incident_id: &str,
        evidence: &[String],
        rules: &[String],
        score: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE incidents SET evidence = ?2, rules = ?3, score = ?4 WHERE incident_id = ?1",
            params![
                incident_id,
                serde_json::to_string(evidence)?,
                serde_json::to_string(rules)?,
                score
            ],
        )?;
        Ok(())
    }

    /// §6: the rules a card merged, oldest first; empty when the id is not in the store.
    pub fn incident_rules(&self, incident_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let rules: Option<String> = conn
            .query_row(
                "SELECT rules FROM incidents WHERE incident_id = ?1",
                [incident_id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(rules
            .as_deref()
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default())
    }

    /// Every stored incident, newest first.
    ///
    /// Row order, not `created_ts`: two firings can share a timestamp, and the timeline must
    /// still show them newest first.
    pub fn incidents(&self) -> Result<Vec<Incident>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT incident_id, rule, tier, severity, score, title, evidence, created_ts, \
                    allowlisted, rules \
             FROM incidents ORDER BY rowid DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            let evidence: String = row.get(6)?;
            Ok(Incident {
                incident_id: row.get(0)?,
                rule: row.get(1)?,
                tier: row.get(2)?,
                severity: row.get(3)?,
                score: row.get(4)?,
                title: row.get(5)?,
                evidence: serde_json::from_str(&evidence).unwrap_or_default(),
                created_ts: row.get(7)?,
                allowlisted: row.get::<_, i64>(8)? != 0,
                rules: row
                    .get::<_, String>(9)
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or_default(),
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    // ---- §6 snooze (T-222) ----

    /// §6's snoozes, oldest first, including the ones that have lapsed: the row is what the user
    /// asked for, and the clock is what ended it.
    pub fn snoozes(&self) -> Result<Vec<SnoozeEntry>, StoreError> {
        let conn = self.conn.lock().unwrap();
        // Created on the first add, so a store that never snoozes pays no root page (§6.9).
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'snooze'",
            [],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT entry_id, scope, value, reason, who, created_ts, until_ts \
             FROM snooze ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SnoozeEntry {
                entry_id: row.get(0)?,
                scope: row.get(1)?,
                value: row.get(2)?,
                reason: row.get(3)?,
                who: row.get(4)?,
                created_ts: row.get(5)?,
                until: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// The snoozes still in force at `now`: §6's mutes end by themselves, so nothing has to
    /// remember to end them.
    pub fn live_snoozes(&self, now: i64) -> Result<Vec<SnoozeEntry>, StoreError> {
        Ok(self
            .snoozes()?
            .into_iter()
            .filter(|entry| entry.until > now)
            .collect())
    }

    /// Record a snooze (§6): `scope` is `rule` or `project`, `value` the rule id or the project
    /// root, `until` the unix second it lapses. The API refuses a window over seven days; the
    /// store keeps the row it is handed so the record is not rewritten after the fact.
    pub fn add_snooze(
        &self,
        scope: &str,
        value: &str,
        reason: &str,
        who: &str,
        ts: &str,
        until: i64,
    ) -> Result<SnoozeEntry, StoreError> {
        let reason = reason.trim();
        if reason.is_empty() || value.trim().is_empty() {
            // §6: a mute is shown with the reason it was muted. Without one it is not.
            return Err(StoreError::MissingField);
        }
        let conn = self.conn.lock().unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS snooze (\
                entry_id TEXT PRIMARY KEY,\
                scope TEXT NOT NULL,\
                value TEXT NOT NULL,\
                reason TEXT NOT NULL,\
                who TEXT NOT NULL,\
                created_ts TEXT NOT NULL,\
                until_ts INTEGER NOT NULL\
             );",
        )?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM snooze", [], |r| r.get(0))?;
        let entry = SnoozeEntry {
            entry_id: format!("sn-{count:05}"),
            scope: scope.trim().to_string(),
            value: value.trim().to_string(),
            reason: reason.to_string(),
            who: who.to_string(),
            created_ts: ts.to_string(),
            until,
        };
        conn.execute(
            "INSERT INTO snooze (entry_id, scope, value, reason, who, created_ts, until_ts) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                entry.entry_id,
                entry.scope,
                entry.value,
                entry.reason,
                entry.who,
                entry.created_ts,
                entry.until
            ],
        )?;
        Ok(entry)
    }

    // ---- §6.1 allowlist (T-220) ----

    /// Every allowlist entry, oldest first, including the removed ones: the table is the history
    /// of the user's decisions, so `removed_ts` marks one instead of deleting it.
    pub fn allowlist(&self) -> Result<Vec<AllowEntry>, StoreError> {
        let conn = self.conn.lock().unwrap();
        // Created on the first add, so a store that never used the allowlist pays no root page
        // (§6.9's footprint, and the cap tests' headroom).
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'allowlist'",
            [],
            |row| row.get(0),
        )?;
        if exists == 0 {
            return Ok(Vec::new());
        }
        let mut stmt = conn.prepare(
            "SELECT entry_id, kind, value, reason, who, created_ts, removed_ts \
             FROM allowlist ORDER BY rowid",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(AllowEntry {
                entry_id: row.get(0)?,
                kind: row.get(1)?,
                value: row.get(2)?,
                reason: row.get(3)?,
                who: row.get(4)?,
                created_ts: row.get(5)?,
                removed_ts: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// The entries in force: no `removed_ts`.
    pub fn live_allowlist(&self) -> Result<Vec<AllowEntry>, StoreError> {
        Ok(self
            .allowlist()?
            .into_iter()
            .filter(|entry| entry.removed_ts.is_none())
            .collect())
    }

    /// Record a decision (§6.1): `kind` is `destination` or `path`, `value` the origin or the
    /// absolute path, `reason` the user's why, `who` the caller the daemon authenticated and `ts`
    /// the daemon's clock. Appending, not upserting: two adds are two rows and two audit events.
    pub fn add_allow(
        &self,
        kind: &str,
        value: &str,
        reason: &str,
        who: &str,
        ts: &str,
    ) -> Result<AllowEntry, StoreError> {
        let conn = self.conn.lock().unwrap();
        Self::insert_allow(&conn, kind, value, reason, who, ts)
    }

    /// `add_allow` and its audit event in ONE transaction (§6.1, T-265): the row and the
    /// `allowlist.add` event both commit, or neither exists. The chain head moves only after the
    /// commit, so a failed add leaves the next append chained to the same head.
    pub fn add_allow_audited(
        &self,
        kind: &str,
        value: &str,
        reason: &str,
        who: &str,
        ts: &str,
        event: &Event,
    ) -> Result<(AllowEntry, EventId), StoreError> {
        self.assert_redacted(event)?;
        let mut chain = self.chain.lock().unwrap();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let entry = Self::insert_allow(&tx, kind, value, reason, who, ts)?;
        let mut next = chain.clone();
        let sealed = next.seal(event.clone())?;
        let id = sealed.id.clone().ok_or(ChainError::Unsealed)?;
        Self::insert_sealed_row(&tx, &sealed)?;
        tx.commit()?;
        *chain = next;
        drop(conn);
        drop(chain);

        self.enforce_cap()?;
        Ok((entry, id))
    }

    fn insert_allow(
        conn: &Connection,
        kind: &str,
        value: &str,
        reason: &str,
        who: &str,
        ts: &str,
    ) -> Result<AllowEntry, StoreError> {
        let reason = reason.trim();
        if reason.is_empty() || value.trim().is_empty() {
            // A decision without a why, or without a what, is not reviewable. The API refuses it
            // first; the store refuses it too so no caller can write one.
            return Err(StoreError::MissingField);
        }
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS allowlist (\
                entry_id TEXT PRIMARY KEY,\
                kind TEXT NOT NULL,\
                value TEXT NOT NULL,\
                reason TEXT NOT NULL,\
                who TEXT NOT NULL,\
                created_ts TEXT NOT NULL,\
                removed_ts TEXT\
             );",
        )?;
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM allowlist", [], |r| r.get(0))?;
        let entry = AllowEntry {
            entry_id: format!("al-{count:05}"),
            kind: kind.trim().to_string(),
            value: value.trim().to_string(),
            reason: reason.to_string(),
            who: who.to_string(),
            created_ts: ts.to_string(),
            removed_ts: None,
        };
        conn.execute(
            "INSERT INTO allowlist (entry_id, kind, value, reason, who, created_ts, removed_ts) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL)",
            params![
                entry.entry_id,
                entry.kind,
                entry.value,
                entry.reason,
                entry.who,
                entry.created_ts
            ],
        )?;
        Ok(entry)
    }

    /// Main DB file, without the WAL companions.
    pub fn main_file_bytes(&self) -> u64 {
        fs::metadata(&self.path).map(|m| m.len()).unwrap_or(0)
    }

    /// Real on-disk footprint: the main DB plus the `-wal` and `-shm` companions.
    ///
    /// In WAL mode the main file does not grow until a checkpoint, so measuring it
    /// alone lets a long-lived `-wal` carry the store far past its cap.
    pub fn footprint_bytes(&self) -> u64 {
        let mut total = self.main_file_bytes();
        for suffix in ["-wal", "-shm"] {
            let mut p = self.path.clone().into_os_string();
            p.push(suffix);
            total += fs::metadata(PathBuf::from(p)).map(|m| m.len()).unwrap_or(0);
        }
        total
    }

    // ---- chain verification / replay ----
    pub fn replay(&self) -> Result<Replay, StoreError> {
        let lines: Vec<String> = {
            let conn = self.conn.lock().unwrap();
            let mut stmt = conn.prepare("SELECT payload FROM events ORDER BY rowid ASC")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            out
        };
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let evicted = self.evicted_ids()?;
        Ok(replay_with_evicted(refs, &evicted)?)
    }
    /// T-243: delete rows a later build must not keep, recording each id exactly as a retention
    /// eviction records one (T-190), so a survivor whose `prev` names the row replays as a trim
    /// and `verify()` still sees an intact chain. Returns the number of rows removed.
    pub fn scrub_events(&self, ids: &[String]) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut removed = 0;
        for id in ids {
            removed += conn.execute("DELETE FROM events WHERE id = ?1", params![id])?;
            conn.execute(
                "INSERT OR IGNORE INTO evicted_events (id) VALUES (?1)",
                params![id],
            )?;
        }
        // As cap eviction does: keep only the ids a surviving row still names.
        conn.execute(
            "DELETE FROM evicted_events \
             WHERE id NOT IN (SELECT prev FROM events WHERE prev IS NOT NULL)",
            [],
        )?;
        Ok(removed)
    }

    pub fn verify(&self) -> Result<Vec<ChainIssue>, StoreError> {
        Ok(self.replay()?.issues)
    }
    pub fn is_intact(&self) -> Result<bool, StoreError> {
        Ok(self.verify()?.is_empty())
    }

    pub fn record_tamper(&self, issue: &ChainIssue) -> Result<EventId, StoreError> {
        let now = now_rfc3339();
        let mono = self.chain.lock().unwrap().last_mono().unwrap_or(0) + 1;
        let mut ev = Event::new(
            EventKind::LogTamper,
            Sensor::Storage,
            Fidelity::High,
            now,
            mono,
        );
        ev.class = Some(issue.to_string());
        self.append(&ev)
    }

    // ---- retention ----
    pub fn retention_class(event: &Event) -> RetentionClass {
        match event.kind {
            // Tamper evidence is an incident-level record.
            EventKind::LogTamper => RetentionClass::Incident,
            // Who allowed what, and why, is as durable as the incident it silenced (§6.1).
            EventKind::AllowlistAdd => RetentionClass::Incident,
            // High-signal (D1/D2) evidence retained for reports.
            EventKind::CanaryTouch
            | EventKind::HookToolUse
            | EventKind::CredentialAccess
            | EventKind::ConfigChange => RetentionClass::D1D2,
            // A read of a secret-bearing path is evidence, not bulk raw data.
            EventKind::FileRead if !event.secret_refs.is_empty() => RetentionClass::D1D2,
            EventKind::FileRead if event.class.as_deref() == Some("secret") => RetentionClass::D1D2,
            // Bulk raw reads of non-secret paths age out quickly.
            EventKind::FileRead => RetentionClass::RawFileRead,
            // Everything else is D3/D4 debugging data.
            _ => RetentionClass::D3D4,
        }
    }
    pub fn retention_days_for(event: &Event) -> i64 {
        Self::retention_class(event).days()
    }

    pub fn prune(&self) -> Result<usize, StoreError> {
        let now = parse_rfc3339(&now_rfc3339()).unwrap_or(0);
        Ok(self.prune_at_unix(now, &BTreeMap::new())?.events)
    }
    pub fn prune_at(&self, now: &str) -> Result<usize, StoreError> {
        Ok(self
            .prune_at_unix(parse_rfc3339(now).unwrap_or(0), &BTreeMap::new())?
            .events)
    }
    /// ARCHITECTURE §8's retention at `now_unix`: every event past its class window, every
    /// incident past 90 days and the triage that belongs to a pruned incident.
    ///
    /// Every removed id is written to `evicted_events` exactly as cap eviction writes one, so a
    /// survivor whose `prev` names the row replays as a trim instead of a `PrevMismatch`
    /// (T-190). `retention` is `storage.retention.*` as class → days.
    pub fn prune_at_unix(
        &self,
        now_unix: i64,
        retention: &BTreeMap<String, i64>,
    ) -> Result<PruneReport, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut report = PruneReport::default();
        let mut due: Option<i64> = None;
        if now_unix > 0 {
            let rows: Vec<(i64, String, String, String)> = {
                let mut stmt = conn.prepare("SELECT rowid, id, ts, payload FROM events")?;
                let mapped = stmt.query_map([], |r| {
                    Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?;
                mapped.collect::<Result<Vec<_>, _>>()?
            };
            for (rowid, id, ts, payload) in rows {
                let days = match serde_json::from_str::<Event>(&payload) {
                    Ok(event) => window(retention, Self::retention_class(&event)),
                    // A row that will not parse keeps the shortest window, as it always has.
                    Err(_) => window(retention, RetentionClass::D3D4),
                };
                let Some(stamp) = parse_rfc3339(&ts) else {
                    continue;
                };
                let expiry = stamp
                    .saturating_add(days.saturating_mul(86400))
                    .saturating_add(1);
                if expiry <= now_unix {
                    conn.execute("DELETE FROM events WHERE rowid = ?1", params![rowid])?;
                    conn.execute(
                        "INSERT OR IGNORE INTO evicted_events (id) VALUES (?1)",
                        params![id],
                    )?;
                    report.events += 1;
                } else {
                    note_due(&mut due, expiry);
                }
            }
            let incident_days = window(retention, RetentionClass::Incident);
            let incidents: Vec<(String, String)> = {
                let mut stmt = conn.prepare("SELECT incident_id, created_ts FROM incidents")?;
                let mapped = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get(1)?)))?;
                mapped.collect::<Result<Vec<_>, _>>()?
            };
            let mut pruned: Vec<String> = Vec::new();
            for (incident_id, created_ts) in incidents {
                let Some(stamp) = parse_rfc3339(&created_ts) else {
                    continue;
                };
                let expiry = stamp
                    .saturating_add(incident_days.saturating_mul(86400))
                    .saturating_add(1);
                if expiry <= now_unix {
                    conn.execute(
                        "DELETE FROM incidents WHERE incident_id = ?1",
                        params![incident_id],
                    )?;
                    pruned.push(incident_id);
                    report.incidents += 1;
                } else {
                    note_due(&mut due, expiry);
                }
            }
            // A triage row is a decision about an incident: a pruned incident takes its own
            // triage with it, and a decision keyed by an id the table never held is left alone.
            for incident_id in &pruned {
                report.triage += conn.execute(
                    "DELETE FROM triage WHERE incident_id = ?1",
                    params![incident_id],
                )?;
            }
            // As cap eviction does: keep only the ids a surviving row still names.
            conn.execute(
                "DELETE FROM evicted_events \
                 WHERE id NOT IN (SELECT prev FROM events WHERE prev IS NOT NULL)",
                [],
            )?;
        }
        report.next_due = due;
        Ok(report)
    }

    // ---- fifo cap ----

    /// Fold the WAL back into the main file so the bytes we just freed stop
    /// counting against the footprint.
    fn checkpoint_wal(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    /// Return the pages freed by the deletes to the filesystem. Without this the main
    /// file keeps its high-water mark and the footprint never falls.
    ///
    /// `incremental_vacuum` releases one page per call, so it is stepped until the
    /// freelist stops shrinking.
    fn reclaim_space(&self) -> Result<(), StoreError> {
        let conn = self.conn.lock().unwrap();
        loop {
            let free: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
            if free <= 0 {
                break;
            }
            conn.execute_batch("PRAGMA incremental_vacuum;")?;
            let after: i64 = conn.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
            if after >= free {
                break;
            }
        }
        Ok(())
    }

    /// Delete the oldest `budget_bytes` worth of payloads from the most expendable
    /// retention class that still has rows (raw reads → D3/D4 → D1/D2 → incidents),
    /// FIFO inside that class. One class per call: a budget that overshoots must not
    /// spill into the class this one protects. Returns the number of rows removed.
    fn evict_bytes(&self, budget_bytes: u64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        let cheapest: Option<i64> =
            conn.query_row("SELECT MIN(class_days) FROM events", [], |r| r.get(0))?;
        let Some(class_days) = cheapest else {
            return Ok(0);
        };
        // `length()` on TEXT counts characters, so cast to BLOB for bytes.
        let doomed: Vec<(i64, String)> = {
            let mut stmt = conn.prepare(concat!(
                "SELECT rowid, id FROM (",
                "SELECT rowid, id, SUM(length(CAST(payload AS BLOB))) ",
                "OVER (ORDER BY rowid ASC) AS cum FROM events WHERE class_days = ?1",
                ") WHERE cum <= ?2"
            ))?;
            let mapped = stmt.query_map(params![class_days, budget_bytes as i64], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        // A single row can be larger than the whole budget (a 40 KiB event under a
        // 64 KiB cap). No batch fits then, but skipping the row would leave the store
        // permanently above its cap: evict the oldest row of this class alone. The
        // caller loops on the real footprint, so this still stops as soon as the cap
        // is met or the store is empty.
        let doomed = if doomed.is_empty() {
            match oldest_row_of_class(&conn, class_days)? {
                Some(row) => vec![row],
                None => return Ok(0),
            }
        } else {
            doomed
        };
        for (rowid, id) in &doomed {
            conn.execute("DELETE FROM events WHERE rowid = ?1", params![rowid])?;
            // Recorded before the file is trimmed: a survivor whose `prev` names this
            // row must replay as a trim, and a later `record_tamper` caller must not
            // file it as a break.
            conn.execute(
                "INSERT OR IGNORE INTO evicted_events (id) VALUES (?1)",
                params![id],
            )?;
        }
        // Keep only the ids a surviving row still names: an id no row points at can
        // never explain a gap, and the table must not keep eating the cap it serves.
        conn.execute(
            "DELETE FROM evicted_events \
             WHERE id NOT IN (SELECT prev FROM events WHERE prev IS NOT NULL)",
            [],
        )?;
        Ok(doomed.len())
    }

    /// Ids that a cap eviction removed, used to explain a gap in `replay`.
    fn evicted_ids(&self) -> Result<HashSet<EventId>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT id FROM evicted_events")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = HashSet::new();
        for row in rows {
            out.insert(EventId::new(row?));
        }
        Ok(out)
    }

    pub fn enforce_cap(&self) -> Result<(), StoreError> {
        let cap = *self.max_bytes.lock().unwrap();
        if self.footprint_bytes() <= cap {
            return Ok(());
        }
        // The WAL holds data waiting to be folded into the main file, not overhead:
        // checking the cap on it would evict every batch. Fold it in first.
        self.checkpoint_wal()?;
        // Evict a little past the deficit: one row per append at the boundary would
        // mean a checkpoint per write.
        let slack = cap / 8;
        loop {
            let footprint = self.footprint_bytes();
            if footprint <= cap {
                return Ok(());
            }
            let deleted = self.evict_bytes(footprint - cap + slack)?;
            self.checkpoint_wal()?;
            // The rows are gone but their pages still sit in the file. Trimming writes
            // through the WAL, so it needs its own checkpoint afterwards.
            self.reclaim_space()?;
            self.checkpoint_wal()?;
            if deleted == 0 {
                // Nothing evictable is left: a cap below the file header plus the fixed
                // `-shm` region cannot be met by dropping rows.
                return Ok(());
            }
        }
    }

    // ---- close/vacuum ----
}

/// The oldest row (rowid ascending) of one retention class.
fn oldest_row_of_class(
    conn: &Connection,
    class_days: i64,
) -> Result<Option<(i64, String)>, StoreError> {
    let mut stmt = conn
        .prepare("SELECT rowid, id FROM events WHERE class_days = ?1 ORDER BY rowid ASC LIMIT 1")?;
    let mut rows = stmt.query(params![class_days])?;
    match rows.next()? {
        Some(row) => Ok(Some((row.get(0)?, row.get(1)?))),
        None => Ok(None),
    }
}

/// Recompute `class_days` for rows written before the column existed.
fn backfill_class_days(conn: &Connection) -> Result<(), StoreError> {
    let rows: Vec<(i64, String)> = {
        let mut stmt = conn.prepare("SELECT rowid, payload FROM events")?;
        let mapped = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        mapped.collect::<Result<Vec<_>, _>>()?
    };
    for (rowid, payload) in rows {
        let days = match serde_json::from_str::<Event>(&payload) {
            Ok(ev) => Store::retention_class(&ev).days(),
            Err(_) => 7,
        };
        conn.execute(
            "UPDATE events SET class_days = ?1 WHERE rowid = ?2",
            params![days, rowid],
        )?;
    }
    Ok(())
}

fn redaction_violation(event: &Event, secrets: &[String]) -> bool {
    let text = serde_json::to_string(event).unwrap_or_default();
    secrets.iter().any(|s| !s.is_empty() && text.contains(s))
}

fn now_rfc3339() -> String {
    time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".to_string())
}

fn parse_rfc3339(s: &str) -> Option<i64> {
    time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339)
        .ok()
        .map(|dt| dt.unix_timestamp())
}

/// §2: how long a destination stays in the table.
pub const DESTINATION_WINDOW: i64 = 30 * 86_400;
/// §2: "first seen" cannot fire until the table has observed this long — otherwise every
/// domain is new on day one.
pub const FIRST_SEEN_OBSERVATION: i64 = 7 * 86_400;

impl Store {
    /// Record that `host` was a destination at `now` (unix seconds) and answer §2's
    /// `dst_first_seen`: the host was absent from the 30-day table *and* the table has observed
    /// for at least seven days. A host last seen more than 30 days ago is gone by the time it is
    /// asked about, so it is new again.
    ///
    /// `now` is a parameter, not a clock read: the caller owns the clock, and a test can walk
    /// day 3, day 8 and day 31 without waiting for them.
    pub fn note_destination(&self, host: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM destinations WHERE last_seen < ?1",
            [now - DESTINATION_WINDOW],
        )?;
        let start = observation_start(&conn, now, "destinations_since")?;
        let known: Option<i64> = conn
            .query_row(
                "SELECT first_seen FROM destinations WHERE host = ?1",
                [host],
                |row| row.get(0),
            )
            .optional()?;
        conn.execute(
            "INSERT INTO destinations (host, first_seen, last_seen) VALUES (?1, ?2, ?2) \
             ON CONFLICT(host) DO UPDATE SET last_seen = ?2",
            params![host, now],
        )?;
        Ok(known.is_none() && now - start >= FIRST_SEEN_OBSERVATION)
    }

    /// §5: when this install's learn window began (unix seconds). Recorded the first time it is
    /// asked and kept, so a restart continues the seven days instead of starting them over
    /// (T-221).
    pub fn learn_since(&self, now: i64) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        observation_start(&conn, now, "learn_since")
    }

    /// When the destination table started observing (unix seconds): created on first use, so a
    /// fresh install cannot call anything first-seen until it has watched for seven days.
    pub fn destination_observation_start(&self, now: i64) -> Result<i64, StoreError> {
        let conn = self.conn.lock().unwrap();
        observation_start(&conn, now, "destinations_since")
    }
}

/// The table's observation start, recorded the first time anyone asks.
fn observation_start(conn: &Connection, now: i64, key: &str) -> Result<i64, StoreError> {
    let stored: Option<String> = conn
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get(0)
        })
        .optional()?;
    if let Some(stored) = stored {
        return Ok(stored.parse().unwrap_or(now));
    }
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)",
        params![key, now.to_string()],
    )?;
    Ok(now)
}
