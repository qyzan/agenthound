//! Event envelope — `docs/detection-spec.md` §1.
//!
//! One event is one JSON object; fields are additive and consumers ignore unknown keys.
//! The envelope here is the part §1 fixes for every kind: identity (`id`, `prev`),
//! ordering (`mono`, `ts`), provenance (`kind`, `sensor`, `fidelity`), and the fields the
//! §1 example carries (`proc`, `path`, `class`, `secret_refs`, `bytes`). Per-kind fields
//! (`dst`, `argv`, `delta`, …) live in [`Event::extras`], one flattened map written through
//! [`Event::set_extra`], which refuses an envelope name (ADR-0009).
//!
//! Canonical form: compact JSON, object keys sorted, `id` excluded from the hashed
//! payload. Canonicalisation is done through an explicit `BTreeMap`, so it does not
//! depend on `serde_json`'s `preserve_order` feature.

mod chain;
mod jsonl;

pub use chain::{Chain, ChainError};
pub use jsonl::{ChainIssue, Replay, from_line, replay, replay_with_evicted, to_line};

use std::collections::BTreeMap;
use std::fmt;

/// The names §1 fixes for the envelope. A flattened extra may not repeat one: serde merges
/// the map into the same JSON object, so one copy would be hashed and the other stored
/// (ADR-0009).
pub const ENVELOPE_KEYS: [&str; 13] = [
    "id",
    "prev",
    "ts",
    "mono",
    "kind",
    "sensor",
    "fidelity",
    "proc",
    "path",
    "class",
    "secret_refs",
    "bytes",
    "extras",
];

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Domain separator for the chain digest, so an `id` can never collide with a hash
/// produced for another purpose (for example a canary digest).
const HASH_DOMAIN: &[u8] = b"agenthound.event.v1\n";

/// `id` of an event: lowercase hex SHA-256, 64 characters.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EventId(String);

impl EventId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for EventId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// One event, as stored and as replayed.
///
/// `id` is `None` until [`Chain::seal`] runs; `prev` is `None` only for the head of a
/// chain. Not `Eq`: the extras map carries [`Value`], which is only `PartialEq`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<EventId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<EventId>,
    /// RFC 3339, UTC, millisecond precision. For humans; `mono` orders events.
    pub ts: String,
    /// Monotonic clock, nanoseconds. Authoritative for ordering.
    pub mono: u64,
    pub kind: EventKind,
    pub sensor: Sensor,
    pub fidelity: Fidelity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proc: Option<Proc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub class: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_refs: Vec<SecretRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Per-kind fields (§1.1), flattened into the same JSON object so the wire and stored
    /// shapes stay flat and the id keeps covering them (ADR-0009).
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extras: BTreeMap<String, Value>,
}

impl Event {
    pub fn new(
        kind: EventKind,
        sensor: Sensor,
        fidelity: Fidelity,
        ts: impl Into<String>,
        mono: u64,
    ) -> Self {
        Self {
            id: None,
            prev: None,
            ts: ts.into(),
            mono,
            kind,
            sensor,
            fidelity,
            proc: None,
            path: None,
            class: None,
            secret_refs: Vec::new(),
            bytes: None,
            extras: BTreeMap::new(),
        }
    }

    /// Attach a per-kind field (§1.1). An envelope name is refused rather than overwritten:
    /// a duplicate key would be merged by serde, so the hashed object and the stored object
    /// could disagree.
    pub fn set_extra(&mut self, key: &str, value: Value) -> Result<(), ExtraError> {
        if ENVELOPE_KEYS.contains(&key) {
            return Err(ExtraError::ReservedKey {
                key: key.to_string(),
            });
        }
        self.extras.insert(key.to_string(), value);
        Ok(())
    }
}

/// Why an extra could not be attached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExtraError {
    /// The name belongs to the envelope ([`ENVELOPE_KEYS`]).
    ReservedKey { key: String },
}

impl fmt::Display for ExtraError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ReservedKey { key } => write!(
                formatter,
                "'{key}' is an envelope field; per-kind fields go in extras"
            ),
        }
    }
}

impl std::error::Error for ExtraError {}

/// Event kinds from §1.1. The string form is the wire form.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    #[serde(rename = "agent.discovered")]
    AgentDiscovered,
    #[serde(rename = "agent.updated")]
    AgentUpdated,
    #[serde(rename = "agent.removed")]
    AgentRemoved,
    #[serde(rename = "proc.exec")]
    ProcExec,
    #[serde(rename = "proc.exit")]
    ProcExit,
    #[serde(rename = "file.read")]
    FileRead,
    #[serde(rename = "file.write")]
    FileWrite,
    #[serde(rename = "net.connect")]
    NetConnect,
    #[serde(rename = "net.egress")]
    NetEgress,
    #[serde(rename = "dns.query")]
    DnsQuery,
    #[serde(rename = "config.change")]
    ConfigChange,
    #[serde(rename = "credential.access")]
    CredentialAccess,
    #[serde(rename = "pkg.install")]
    PkgInstall,
    #[serde(rename = "pkg.script")]
    PkgScript,
    #[serde(rename = "hook.tool_use")]
    HookToolUse,
    #[serde(rename = "canary.touch")]
    CanaryTouch,
    #[serde(rename = "log.tamper")]
    LogTamper,
    /// §1.1 / §6.1: the audit row an `allowlist.add` writes (T-220).
    #[serde(rename = "allowlist.add")]
    AllowlistAdd,
}

/// Which sensor emitted the event (the "Emitted by" column of §1.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sensor {
    Inventory,
    Process,
    File,
    Net,
    Config,
    Credential,
    Package,
    Hooks,
    Canary,
    Proxy,
    Storage,
    /// The daemon itself, for the rows it writes about its own decisions (§6.1).
    Daemon,
}

/// What the sensor can actually see, so a weak signal never renders as a strong one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fidelity {
    High,
    Medium,
    Low,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cmdline: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lineage: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<ProcAgent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcAgent {
    pub family: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
}

/// Metadata about a secret encountered — never the value (§1.2, ADR-0002).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretRef {
    pub label: String,
    pub len: u64,
    /// HMAC-SHA256(salt, value): comparable only on this install.
    pub digest: String,
}

/// Canonical JSON of an event: compact, keys sorted, `id` optional.
///
/// Returns text, not bytes, because it is both the hashed payload and (with `id`) the
/// stored line.
pub fn canonical(event: &Event, include_id: bool) -> Result<String, serde_json::Error> {
    let value = serde_json::to_value(event)?;
    canonical_value(value, include_id)
}

/// Canonicalise an already-parsed object. Shared by the writer and by replay, so a
/// stored row is verified against the bytes it was hashed from rather than against the
/// current struct shape — additive fields stay verifiable.
pub(crate) fn canonical_value(value: Value, include_id: bool) -> Result<String, serde_json::Error> {
    let Value::Object(map) = value else {
        return Err(serde::de::Error::custom("event must be a JSON object"));
    };

    let sorted: BTreeMap<&str, Value> = map
        .iter()
        .filter(|(key, _)| include_id || key.as_str() != "id")
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();

    serde_json::to_string(&sorted)
}

/// `id = H(prev ‖ canonical_json(event_without_id))` (§1).
///
/// Plain SHA-256, not HMAC: the chain must be verifiable without the per-install salt,
/// which is reserved for secret digests (ADR-0002).
pub fn digest(prev: Option<&EventId>, canonical_payload: &str) -> EventId {
    let mut hasher = Sha256::new();
    hasher.update(HASH_DOMAIN);
    hasher.update(prev.map(EventId::as_str).unwrap_or(""));
    hasher.update(canonical_payload.as_bytes());
    EventId::new(hex(hasher.finalize()))
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;

    let bytes = bytes.as_ref();
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

#[cfg(test)]
mod tests;
