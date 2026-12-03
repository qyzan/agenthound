//! Cheap gate: O(1) filter before any rule sees an event (ARCHITECTURE §6.6).
//!
//! Every event passes the gate before reaching the detector. Events that are filtered
//! (gate "hit") are stored as cheap rows but never evaluated. Events that pass
//! (gate "miss") proceed to the detector.
//!
//! Two filters, in order:
//!   1. Path class set — only known secret-class paths proceed (when configured).
//!   2. Destination allowlist — bloom filter (fast negative) + exact set.
//!
//! The lineage cache resolves a pid to its session for attribution; it is not a filter: an
//! unknown pid is exactly what detection is for, so it always proceeds.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

// ---------------------------------------------------------------------------
// Bloom filter (false positives only, never false negatives)
// ---------------------------------------------------------------------------

/// A simple bloom filter for membership testing.
///
/// Can only produce false positives, never false negatives. A miss means the
/// value is definitely not in the set; a hit means it might be (check exact set).
pub struct BloomFilter {
    bits: Vec<u64>,
    num_hashes: usize,
    size: usize, // number of bits
}

impl BloomFilter {
    /// Create a new bloom filter tuned for `expected_count` insertions and
    /// target false-positive rate `fp_rate` (clamped to (0, 1)).
    pub fn new(expected_count: usize, fp_rate: f64) -> Self {
        let n = expected_count.max(1);
        // Clamp fp_rate to a sane range to avoid NaN / infinity.
        let p = fp_rate.clamp(1e-9, 1.0 - 1e-9);
        // m = -n * ln(p) / (ln 2)^2
        let m = ((-((n as f64) * p.ln()) / (2.0_f64.ln()).powi(2)) as usize).max(64);
        // k = (m/n) * ln(2)
        let k = ((m as f64 / n as f64) * 2.0_f64.ln()).ceil() as usize;
        Self {
            bits: vec![0u64; m.div_ceil(64)],
            num_hashes: k.max(1),
            size: m,
        }
    }

    /// Insert a value into the filter.
    pub fn insert(&mut self, value: &[u8]) {
        for i in 0..self.num_hashes {
            let idx = self.hash(value, i) % self.size;
            self.bits[idx / 64] |= 1 << (idx % 64);
        }
    }

    /// Returns `true` if the value might be in the set (possible false positive).
    /// Returns `false` if the value is definitely not in the set.
    pub fn might_contain(&self, value: &[u8]) -> bool {
        for i in 0..self.num_hashes {
            let idx = self.hash(value, i) % self.size;
            if self.bits[idx / 64] & (1 << (idx % 64)) == 0 {
                return false;
            }
        }
        true
    }

    fn hash(&self, value: &[u8], seed: usize) -> usize {
        use std::collections::hash_map::DefaultHasher;
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        seed.hash(&mut hasher);
        hasher.finish() as usize
    }
}

impl Default for BloomFilter {
    fn default() -> Self {
        Self::new(64, 0.01)
    }
}

// ---------------------------------------------------------------------------
// Path class set
// ---------------------------------------------------------------------------

/// A precomputed set of known secret path classes.
///
/// When active, an event passes the gate only if its `class` field is in this set (or the event
/// has no class field, meaning it is not a path event). `new` always activates the check;
/// `Default` leaves it off, so an unconfigured gate filters nothing.
#[derive(Default)]
pub struct PathClassSet {
    classes: HashSet<String>,
    /// `false` by default: a set nobody configured does not filter.
    active: bool,
}

impl PathClassSet {
    pub fn new(classes: &[&str]) -> Self {
        Self {
            classes: classes.iter().map(|s| s.to_string()).collect(),
            active: true,
        }
    }

    pub fn insert(&mut self, class: &str) {
        self.classes.insert(class.to_string());
        self.active = true;
    }

    pub fn contains(&self, class: &str) -> bool {
        self.classes.contains(class)
    }

    /// Whether an unlisted class is filtered. Off for the default set.
    pub fn is_active(&self) -> bool {
        self.active
    }
}

// ---------------------------------------------------------------------------
// Destination allowlist (bloom + exact set)
// ---------------------------------------------------------------------------

/// Destination allowlist using a bloom filter for fast negatives and an exact
/// set for confirmation.
///
/// An event passes the gate only if its destination is NOT allowlisted (i.e. it
/// is a first-seen or suspicious destination).
pub struct DestinationAllowlist {
    bloom: BloomFilter,
    exact: HashSet<String>,
}

impl DestinationAllowlist {
    pub fn new(expected_count: usize, fp_rate: f64) -> Self {
        Self {
            bloom: BloomFilter::new(expected_count, fp_rate),
            exact: HashSet::new(),
        }
    }

    /// Add a destination to the allowlist.
    pub fn insert(&mut self, destination: &str) {
        self.bloom.insert(destination.as_bytes());
        self.exact.insert(destination.to_string());
    }

    /// Returns `true` if the destination is definitely allowlisted.
    pub fn is_allowlisted(&self, destination: &str) -> bool {
        if !self.bloom.might_contain(destination.as_bytes()) {
            // Bloom miss → definitely not in the allowlist
            return false;
        }
        // Bloom hit → check exact set
        self.exact.contains(destination)
    }
}

impl Default for DestinationAllowlist {
    fn default() -> Self {
        Self::new(64, 0.01)
    }
}

// ---------------------------------------------------------------------------
// Lineage cache (pid → session, memoised, invalidated on exec/exit)
// ---------------------------------------------------------------------------

/// Memoised pid → session lookup. Invalidated on exec/exit.
pub struct LineageCache {
    map: HashMap<u32, String>,
}

impl LineageCache {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
        }
    }

    /// Register a pid as belonging to a session.
    pub fn register(&mut self, pid: u32, session: &str) {
        self.map.insert(pid, session.to_string());
    }

    /// Invalidate a pid from the cache (on exec/exit).
    pub fn invalidate(&mut self, pid: u32) {
        self.map.remove(&pid);
    }

    /// Look up the session for a pid.
    pub fn lookup(&self, pid: u32) -> Option<&str> {
        self.map.get(&pid).map(|s| s.as_str())
    }
}

impl Default for LineageCache {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Cheap gate
// ---------------------------------------------------------------------------

/// The cheap gate: O(1) filter before any rule sees an event.
///
/// Combines two filters:
///   1. Path class set — known secret classes pass; other classes are filtered when the set is
///      active (a `Default` gate has it off).
///   2. Destination allowlist — allowlisted destinations are filtered (safe);
///      non-allowlisted destinations pass (suspicious).
///
/// The lineage cache is kept for attribution only (`session_for`). An unknown pid is not a
/// reason to skip an event: an unrecognised process is precisely what the rules are looking for.
///
/// An event passes the gate (returns `true`) if it is NOT filtered by any check.
/// Events that pass proceed to the detector; filtered events are stored as cheap rows.
#[derive(Default)]
pub struct CheapGate {
    path_classes: PathClassSet,
    allowlist: DestinationAllowlist,
    lineage: LineageCache,
}

impl CheapGate {
    /// Create a new cheap gate.
    ///
    /// - `path_classes`: known secret path classes.
    /// - `allowlist_destinations`: known-safe destinations for the bloom + exact set.
    /// - `fp_rate`: target false-positive rate for the bloom filter.
    pub fn new(path_classes: &[&str], allowlist_destinations: &[&str], fp_rate: f64) -> Self {
        let mut allowlist = DestinationAllowlist::new(allowlist_destinations.len(), fp_rate);
        for dest in allowlist_destinations {
            allowlist.insert(dest);
        }
        Self {
            path_classes: PathClassSet::new(path_classes),
            allowlist,
            lineage: LineageCache::new(),
        }
    }

    /// Register a pid → session mapping (called when an agent session starts).
    pub fn register_session(&mut self, pid: u32, session: &str) {
        self.lineage.register(pid, session);
    }

    /// Invalidate a pid mapping (called on exec/exit).
    pub fn invalidate(&mut self, pid: u32) {
        self.lineage.invalidate(pid);
    }

    /// Insert a destination into the allowlist at runtime.
    pub fn allowlist_insert(&mut self, destination: &str) {
        self.allowlist.insert(destination);
    }

    /// Insert a path class into the set at runtime.
    pub fn path_class_insert(&mut self, class: &str) {
        self.path_classes.insert(class);
    }

    /// The session a pid belongs to, when the lineage cache knows it. The gate never filters on
    /// this: the detector needs unknown pids too.
    pub fn session_for(&self, pid: u32) -> Option<&str> {
        self.lineage.lookup(pid)
    }

    /// Check if an event passes the cheap gate.
    ///
    /// Returns `true` if the event should proceed to the detector.
    /// Returns `false` if the event is filtered (stored as cheap row only).
    pub fn passes(&self, event: &serde_json::Value) -> bool {
        // 1. Path class check (only when the set is configured)
        if let Some(class) = event.get("class").and_then(|v| v.as_str()) {
            if self.path_classes.is_active() && !self.path_classes.contains(class) {
                return false; // filtered: not a known secret class
            }
        }

        // 2. Destination allowlist check
        if let Some(dest) = extract_destination(event) {
            if self.allowlist.is_allowlisted(&dest) {
                return false; // filtered: destination is allowlisted (safe)
            }
        }

        // A pid the lineage cache does not know is not filtered: the unknown process is the
        // interesting one. The cache only answers `session_for`.
        true
    }
}

/// Extract a destination string from an event, if present.
fn extract_destination(event: &serde_json::Value) -> Option<String> {
    // Try dst as object with sni field (net.egress events)
    if let Some(dst) = event.get("dst") {
        if let Some(sni) = dst.get("sni").and_then(|v| v.as_str()) {
            return Some(sni.to_string());
        }
        if let Some(s) = dst.as_str() {
            return Some(s.to_string());
        }
    }
    // Try host field
    if let Some(host) = event.get("host").and_then(|v| v.as_str()) {
        return Some(host.to_string());
    }
    None
}
