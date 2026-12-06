//! Rule bundles (`docs/adr/0011-rule-bundles.md`): one signed envelope, verified before anything
//! in it is used, stored so that a refusal never replaces what already works.
//!
//! The unit is the whole document: `body` is the bundle, `signature` is Ed25519 over `body`'s
//! exact bytes, and a rule inside the body carries the sha256 of its own TOML. Verification,
//! size limits, the version increase and the sha256 checks all run before a caller sees a
//! `Bundle`, so nothing downstream has to re-check what arrived.
//!
//! Where a bundle comes from (the URL, TLS, the 24 h cadence, the cord) is the daemon's side of
//! the ADR; this module only decides whether a document may be trusted and how it is stored.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// The only schema this build understands; anything else is refused rather than guessed at.
pub const BUNDLE_SCHEMA: &str = "agenthound.rules/v1";

/// ADR-0011 §1: one document cannot become a memory problem.
pub const BUNDLE_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const BUNDLE_MAX_RULES: usize = 500;
pub const RULE_MAX_BYTES: usize = 64 * 1024;

/// The channel a bundle was published for, and the run's choice of it (`rules.channel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Stable,
    Beta,
    /// Never fetch: the run keeps the bundle it has (ADR-0011 §2).
    Pinned,
}

impl Channel {
    pub fn word(self) -> &'static str {
        match self {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Pinned => "pinned",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "stable" => Some(Channel::Stable),
            "beta" => Some(Channel::Beta),
            "pinned" => Some(Channel::Pinned),
            _ => None,
        }
    }
}

impl From<agenthound_core::settings::RulesChannel> for Channel {
    fn from(channel: agenthound_core::settings::RulesChannel) -> Self {
        match channel {
            agenthound_core::settings::RulesChannel::Stable => Channel::Stable,
            agenthound_core::settings::RulesChannel::Beta => Channel::Beta,
            agenthound_core::settings::RulesChannel::Pinned => Channel::Pinned,
        }
    }
}

/// ADR-0011 §6: whether this run may fetch at all. `pinned` never fetches, the cord
/// (`alerts.no_egress`) stops the fetch with the sinks and the heartbeat, and a build with no
/// bundle key could not verify what it downloaded, so it does not ask.
pub fn fetch_allowed(channel: Channel, no_egress: bool, key_present: bool) -> bool {
    channel != Channel::Pinned && !no_egress && key_present
}

/// Why a document was refused. Every variant means the same thing to the caller: keep what you
/// have (ADR-0011 §5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotAnEnvelope(String),
    Schema(String),
    UnknownKey(String),
    Signature,
    TooLarge(usize),
    TooManyRules(usize),
    RuleTooLarge(String),
    RuleDigest(String),
    Version { stored: u64, offered: u64 },
    RuleData { id: String, why: String },
    Store(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NotAnEnvelope(why) => write!(formatter, "not a bundle envelope: {why}"),
            Refusal::Schema(schema) => write!(
                formatter,
                "bundle schema {schema:?} is not {BUNDLE_SCHEMA:?}"
            ),
            Refusal::UnknownKey(id) => write!(formatter, "bundle signed by an unknown key {id:?}"),
            Refusal::Signature => formatter.write_str("bundle signature does not match its body"),
            Refusal::TooLarge(bytes) => write!(
                formatter,
                "bundle is {bytes} bytes, over the {BUNDLE_MAX_BYTES}-byte limit"
            ),
            Refusal::TooManyRules(count) => write!(
                formatter,
                "bundle carries {count} rules, over the {BUNDLE_MAX_RULES}-rule limit"
            ),
            Refusal::RuleTooLarge(id) => write!(
                formatter,
                "rule {id} is over the {RULE_MAX_BYTES}-byte limit"
            ),
            Refusal::RuleDigest(id) => {
                write!(formatter, "rule {id}'s bytes do not match its sha256")
            }
            Refusal::Version { stored, offered } => write!(
                formatter,
                "bundle version {offered} is not newer than the stored {stored}"
            ),
            Refusal::RuleData { id, why } => write!(formatter, "rule {id} does not load: {why}"),
            Refusal::Store(why) => write!(formatter, "the bundle store: {why}"),
        }
    }
}

/// The public keys this build trusts: `key_id → 32-byte Ed25519 key` (ADR-0011 §4).
#[derive(Debug, Clone, Default)]
pub struct Keys {
    by_id: std::collections::BTreeMap<String, [u8; 32]>,
}

impl Keys {
    pub fn new(pairs: impl IntoIterator<Item = (String, [u8; 32])>) -> Self {
        Self {
            by_id: pairs.into_iter().collect(),
        }
    }

    pub fn insert(&mut self, key_id: impl Into<String>, key: [u8; 32]) {
        self.by_id.insert(key_id.into(), key);
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// The key a build ships. The maintainers' offline public key is published with the first
    /// bundle; a build that has none fetches nothing and says so (`fetch_allowed` is false, the
    /// doctor row reads "no key in this build") rather than trusting something it cannot check.
    pub fn shipped() -> Self {
        let mut keys = Keys::default();
        if let Some(hex) = option_env!("AGENTHOUND_RULES_KEY")
            && let Some((id, key)) = hex.split_once(':')
            && let Ok(bytes) = decode_hex32(key)
        {
            keys.insert(id, bytes);
        }
        keys
    }
}

fn decode_hex32(text: &str) -> Result<[u8; 32], String> {
    let text = text.trim();
    if text.len() != 64 {
        return Err(format!("a key is 64 hex characters, got {}", text.len()));
    }
    let mut out = [0u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .map_err(|error| format!("not hex: {error}"))?;
    }
    Ok(out)
}

/// The envelope as published: the body is a string so the bytes that were signed are the bytes
/// that are verified, never a re-serialization (ADR-0011 §1).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: String,
    body: String,
    signature: String,
    key_id: String,
}

/// One rule of a bundle: the same TOML `rules/detection/<id>.toml` ships, plus its digest so it
/// cannot be swapped after signing.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleRule {
    pub id: String,
    pub path: String,
    pub sha256: String,
    pub toml: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Body {
    channel: String,
    version: u64,
    issued_at: String,
    rules: Vec<BundleRule>,
}

/// A verified bundle: what the daemon runs with, and what it reports.
#[derive(Debug, Clone)]
pub struct Bundle {
    pub channel: String,
    pub version: u64,
    pub issued_at: String,
    pub key_id: String,
    pub rules: Vec<BundleRule>,
}

impl Bundle {
    /// The bundle's replacement for one shipped rule, if it carries that rule at all.
    pub fn rule_data(&self, id: &str) -> Option<&str> {
        self.rules
            .iter()
            .find(|rule| rule.id == id)
            .map(|rule| rule.toml.as_str())
    }
}

/// Verify a document and return the bundle in it, or the reason it may not be used.
pub fn verify(raw: &str, keys: &Keys) -> Result<Bundle, Refusal> {
    if raw.len() > BUNDLE_MAX_BYTES {
        return Err(Refusal::TooLarge(raw.len()));
    }
    let envelope: Envelope =
        serde_json::from_str(raw).map_err(|error| Refusal::NotAnEnvelope(error.to_string()))?;
    if envelope.schema != BUNDLE_SCHEMA {
        return Err(Refusal::Schema(envelope.schema));
    }
    let key = keys
        .by_id
        .get(&envelope.key_id)
        .ok_or_else(|| Refusal::UnknownKey(envelope.key_id.clone()))?;
    let signature = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        envelope.signature.trim(),
    )
    .map_err(|error| Refusal::NotAnEnvelope(format!("signature is not base64: {error}")))?;
    if ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, key)
        .verify(envelope.body.as_bytes(), &signature)
        .is_err()
    {
        return Err(Refusal::Signature);
    }
    let body: Body = serde_json::from_str(&envelope.body)
        .map_err(|error| Refusal::NotAnEnvelope(error.to_string()))?;
    if body.rules.len() > BUNDLE_MAX_RULES {
        return Err(Refusal::TooManyRules(body.rules.len()));
    }
    for rule in &body.rules {
        if rule.toml.len() > RULE_MAX_BYTES {
            return Err(Refusal::RuleTooLarge(rule.id.clone()));
        }
        let digest = hex(&Sha256::digest(rule.toml.as_bytes()));
        if !digest.eq_ignore_ascii_case(rule.sha256.trim()) {
            return Err(Refusal::RuleDigest(rule.id.clone()));
        }
    }
    Ok(Bundle {
        channel: body.channel,
        version: body.version,
        issued_at: body.issued_at,
        key_id: envelope.key_id,
        rules: body.rules,
    })
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// What the store remembers about the bundle on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredMeta {
    pub channel: String,
    pub version: u64,
    pub issued_at: String,
    pub key_id: String,
    pub sha256: String,
}

/// The files a stored bundle is made of, in the data directory (ADR-0011 §5).
pub fn bundle_path(dir: &Path) -> PathBuf {
    dir.join("bundle.json")
}

pub fn meta_path(dir: &Path) -> PathBuf {
    dir.join("meta.json")
}

/// Install a bundle: verify it, let the caller prove it loads, then replace the stored pair with
/// an atomic rename. Anything that fails leaves both files exactly as they were.
pub fn install(
    dir: &Path,
    raw: &str,
    keys: &Keys,
    validate: &dyn Fn(&Bundle) -> Result<(), Refusal>,
) -> Result<Bundle, Refusal> {
    let bundle = verify(raw, keys)?;
    if let Some(stored) = stored_version(dir)
        && bundle.version <= stored
    {
        return Err(Refusal::Version {
            stored,
            offered: bundle.version,
        });
    }
    validate(&bundle)?;
    std::fs::create_dir_all(dir).map_err(|error| Refusal::Store(error.to_string()))?;
    let meta = StoredMeta {
        channel: bundle.channel.clone(),
        version: bundle.version,
        issued_at: bundle.issued_at.clone(),
        key_id: bundle.key_id.clone(),
        sha256: hex(&Sha256::digest(raw.as_bytes())),
    };
    let meta_text =
        serde_json::to_string_pretty(&meta).map_err(|error| Refusal::Store(error.to_string()))?;
    write_atomic(&bundle_path(dir), raw.as_bytes())?;
    write_atomic(&meta_path(dir), meta_text.as_bytes())?;
    Ok(bundle)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, bytes).map_err(|error| Refusal::Store(error.to_string()))?;
    std::fs::rename(&temporary, path).map_err(|error| Refusal::Store(error.to_string()))
}

/// The stored bundle's version, from `meta.json` alone — what a new bundle has to beat.
pub fn stored_version(dir: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(meta_path(dir)).ok()?;
    let meta: StoredMeta = serde_json::from_str(&text).ok()?;
    Some(meta.version)
}

pub fn stored_meta(dir: &Path) -> Option<StoredMeta> {
    let text = std::fs::read_to_string(meta_path(dir)).ok()?;
    serde_json::from_str(&text).ok()
}

/// The bundle on disk, re-verified with this build's keys: a store written by another build's key
/// is as untrusted as one downloaded today (ADR-0011 §5: what is on disk was accepted once).
pub fn load_verified(dir: &Path, keys: &Keys) -> Result<Option<Bundle>, Refusal> {
    let raw = match std::fs::read_to_string(bundle_path(dir)) {
        Ok(raw) => raw,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Refusal::Store(error.to_string())),
    };
    verify(&raw, keys).map(Some)
}
