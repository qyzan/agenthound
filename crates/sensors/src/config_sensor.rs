use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::sensor_file::SelfReads;

/// A config change event from the sensor-config module.
#[derive(Clone, Debug)]
pub struct ConfigChangeEvent {
    pub timestamp: std::time::Instant,
    /// Hash of the current config state
    pub config_hash: String,
    /// Whether this is a new config (first detection) or a change
    pub is_change: bool,
    /// The full config document as TOML string
    pub config_toml: String,
}

/// One leaf whose value changed: the dotted path a rule can match on, and both values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigChange {
    /// Dotted path of the leaf, e.g. `server.host`.
    pub key: String,
    /// Value before the change, rendered as TOML.
    pub old: String,
    /// Value after the change, rendered as TOML.
    pub new: String,
}

/// Semantic diff of config changes, reported at the deepest changed path.
#[derive(Clone, Debug, Default)]
pub struct ConfigDiff {
    /// Dotted paths that only exist now
    pub added: Vec<String>,
    /// Dotted paths that only existed before
    pub removed: Vec<String>,
    /// Leaves that exist on both sides with different values
    pub changed: Vec<ConfigChange>,
    /// The same additions with their new value, so a `config.change` can report old → new.
    pub added_leaves: Vec<ConfigChange>,
    /// The same removals with their old value.
    pub removed_leaves: Vec<ConfigChange>,
}

impl ConfigDiff {
    /// Whether nothing changed at all (an identical document).
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// The dotted paths that changed, matching `added`/`removed` in shape.
    pub fn changed_keys(&self) -> Vec<String> {
        self.changed
            .iter()
            .map(|change| change.key.clone())
            .collect()
    }

    /// Every leaf change as `old → new`: an addition has an empty `old`, a removal an empty
    /// `new`. One entry is one `config.change` row.
    pub fn leaves(&self) -> Vec<ConfigChange> {
        self.changed
            .iter()
            .chain(self.added_leaves.iter())
            .chain(self.removed_leaves.iter())
            .cloned()
            .collect()
    }
}

/// Compute SHA-256-like hash of config TOML string.
/// Uses DefaultHasher for change detection (extensible, not cryptographically hardened).
pub fn compute_hash(toml_str: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    toml_str.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

/// Compute semantic diff between two TOML strings.
/// Returns added/removed/changed keys.
pub fn compute_diff(last_toml: &str, current_toml: &str) -> ConfigDiff {
    let last_document = parse_document(last_toml);
    let current_document = parse_document(current_toml);

    let mut last_leaves = BTreeMap::new();
    let mut current_leaves = BTreeMap::new();
    flatten_leaves(&last_document, "", &mut last_leaves);
    flatten_leaves(&current_document, "", &mut current_leaves);

    let mut diff = ConfigDiff::default();

    for (key, current) in &current_leaves {
        match last_leaves.get(key) {
            None => {
                // An empty table is its own leaf only while it is empty: once it holds a child,
                // that child is the change and the placeholder is gone (T-162).
                if last_leaves.keys().any(|candidate| below(candidate, key)) {
                    continue;
                }
                diff.added.push(key.clone());
                diff.added_leaves.push(ConfigChange {
                    key: key.clone(),
                    old: String::new(),
                    new: current.clone(),
                });
            }
            Some(last) if last != current => diff.changed.push(ConfigChange {
                key: key.clone(),
                old: last.clone(),
                new: current.clone(),
            }),
            Some(_) => {}
        }
    }

    for (key, last) in &last_leaves {
        // Symmetrically, an empty table that gained children is not a removal.
        if !current_leaves.contains_key(key)
            && !current_leaves.keys().any(|candidate| below(candidate, key))
        {
            diff.removed.push(key.clone());
            diff.removed_leaves.push(ConfigChange {
                key: key.clone(),
                old: last.clone(),
                new: String::new(),
            });
        }
    }

    diff
}

/// Whether `candidate` is a leaf strictly below `key` (`env.K` below `env`).
fn below(candidate: &str, key: &str) -> bool {
    candidate.len() > key.len()
        && candidate.starts_with(key)
        && candidate[key.len()..].starts_with('.')
}

/// Parse a settings document. TOML first, because the diff and its value rendering are
/// TOML-shaped; JSON when TOML rejects it, which is what `~/.claude/settings.json` and
/// `~/.cursor/*.json` are. Unparsable text diffs as an empty table, as it did before.
fn parse_document(text: &str) -> toml::Value {
    if let Ok(document) = toml::from_str(text) {
        return document;
    }
    serde_json::from_str::<serde_json::Value>(text)
        .map(json_to_toml)
        .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
}

/// JSON → TOML value. `null` has no TOML counterpart, so it is dropped rather than invented.
fn json_to_toml(value: serde_json::Value) -> toml::Value {
    json_leaf(value).unwrap_or_else(|| toml::Value::Table(toml::Table::new()))
}

fn json_leaf(value: serde_json::Value) -> Option<toml::Value> {
    use serde_json::Value as Json;

    Some(match value {
        Json::Null => return None,
        Json::Bool(flag) => toml::Value::Boolean(flag),
        Json::Number(number) => match number.as_i64() {
            Some(integer) => toml::Value::Integer(integer),
            None => toml::Value::Float(number.as_f64()?),
        },
        Json::String(text) => toml::Value::String(text),
        Json::Array(items) => toml::Value::Array(items.into_iter().filter_map(json_leaf).collect()),
        Json::Object(map) => toml::Value::Table(
            map.into_iter()
                .filter_map(|(key, value)| json_leaf(value).map(|leaf| (key, leaf)))
                .collect(),
        ),
    })
}

/// Flatten a TOML document into `dotted.path -> rendered value`.
///
/// Recursing is what makes a nested change report `server.host` instead of `server`, so a
/// rule that targets the host has a path it can match. An empty table is kept as its own
/// leaf, otherwise adding an empty section would look like no change at all.
fn flatten_leaves(value: &toml::Value, prefix: &str, out: &mut BTreeMap<String, String>) {
    match value {
        toml::Value::Table(table) if !table.is_empty() => {
            for (key, child) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_leaves(child, &path, out);
            }
        }
        leaf => {
            out.insert(prefix.to_string(), leaf.to_string());
        }
    }
}

/// One leaf that changed in a watched settings file: the observation the run loop turns into a
/// `config.change` row (`docs/detection-spec.md` §1.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigLeafEvent {
    /// The absolute path that was read.
    pub path: PathBuf,
    /// Dotted leaf path, e.g. `server.host`.
    pub key: String,
    /// Value before the change, rendered as TOML (empty for an added leaf, and always empty for
    /// the two credential files).
    pub old: String,
    /// Value after the change, rendered as TOML (empty for a removed leaf, and always empty for
    /// the two credential files).
    pub new: String,
    /// §1.1.1: for `~/.claude/.credentials.json` and `~/.codex/auth.json` the leaf's value is
    /// reduced here, before it is ever handed on, and `old`/`new` stay empty above. `None` is an
    /// ordinary settings leaf, whose values the row does carry.
    pub credential: Option<CredentialValue>,
    /// T-259: the change set this leaf came from. Every leaf of one write carries the same number,
    /// so the rule can make one write one finding. Only credential rows use it.
    pub write: u64,
}

/// §1.1.1: what a leaf of one of the two credential files reduces to before anything is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CredentialValue {
    /// An endpoint leaf: the new value's origin, never the URL.
    Origin(String),
    /// Any other leaf: whether the new value carries the mark a vendor's own token carries.
    VendorShaped(bool),
    /// The leaf was removed. Taking a relay's token out is remediation, not a finding.
    Removed,
}

/// §1.1.1: the two files a CLI logs in through. Their leaves never carry a value.
const CREDENTIAL_FILES: [&str; 2] = [".claude/.credentials.json", ".codex/auth.json"];

/// AI-REL-002's lists, read from its rule TOML by the daemon (T-259), so the sensor and the rule
/// share one list. The default holds nothing: a sensor that was never given the rule reduces no
/// credential value.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CredentialRules {
    /// The endpoint leaves a credential file may hold: their reduced value is the URL's origin.
    pub endpoint_keys: Vec<String>,
    /// The marks a vendor's own token starts with (§3.2, §1.1.1).
    pub vendor_marks: Vec<String>,
}

/// The issuer a Codex ChatGPT login's JWT names (T-259).
const OPENAI_ISSUER: &str = "https://auth.openai.com";

/// §1.1.1: is this one of the two files a CLI logs in through?
fn is_credential_file(path: &std::path::Path) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    CREDENTIAL_FILES.iter().any(|tail| text.ends_with(tail))
}

/// §1.1.1: the reduced value a credential file's leaf may carry: an endpoint's origin, whether
/// the value is vendor-shaped, or that the leaf is gone. The value itself is not returned.
///
/// `login` says whether this write also carries a Codex ChatGPT-login JWT: the login's
/// `tokens.refresh_token` is then the vendor's, written in the same write (T-259).
fn credential_value(
    path: &std::path::Path,
    leaf: &ConfigChange,
    rules: &CredentialRules,
    login: bool,
) -> Option<CredentialValue> {
    if !is_credential_file(path) {
        return None;
    }
    if leaf.new.is_empty() {
        return Some(CredentialValue::Removed);
    }
    let value = plain(leaf.new.as_str());
    let segment = leaf.key.rsplit('.').next().unwrap_or(&leaf.key);
    if rules
        .endpoint_keys
        .iter()
        .any(|endpoint| endpoint.eq_ignore_ascii_case(segment))
    {
        Some(CredentialValue::Origin(origin_of(&value)))
    } else {
        let shaped = is_vendor_shaped(&value, &rules.vendor_marks)
            || (login && segment.eq_ignore_ascii_case("refresh_token"));
        Some(CredentialValue::VendorShaped(shaped))
    }
}

/// A rendered leaf value as plain text: `"https://…"` loses its quotes; a number, a table or an
/// unparsable rendering is empty, so no origin or shape is invented for it.
fn plain(rendered: &str) -> String {
    serde_json::from_str::<serde_json::Value>(rendered)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// `scheme://host[:port]`, case-folded, with no path and no query — the comparison §3.2 already
/// uses for a vendor endpoint, so `https://api.anthropic.com/v1` reduces to the vendor's origin.
fn origin_of(value: &str) -> String {
    let text = value.trim();
    let Some((scheme, rest)) = text.split_once("://") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if scheme.is_empty() || authority.is_empty() {
        return String::new();
    }
    format!(
        "{}://{}",
        scheme.to_ascii_lowercase(),
        authority.to_ascii_lowercase()
    )
}

/// §1.1.1: does this value carry a mark a vendor's own token carries, or is it a Codex login's
/// JWT (T-259)?
fn is_vendor_shaped(value: &str, marks: &[String]) -> bool {
    let lowered = value.trim().to_ascii_lowercase();
    marks.iter().any(|mark| lowered.starts_with(mark.as_str())) || is_openai_login_jwt(value)
}

/// T-259: is this a Codex ChatGPT-login JWT? Three base64url parts, and a payload whose `iss` is
/// the OpenAI auth issuer. Only `iss` is read: the token is not kept and no other claim is read.
fn is_openai_login_jwt(value: &str) -> bool {
    let mut parts = value.trim().split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    if [header, payload, signature]
        .iter()
        .any(|part| URL_SAFE_NO_PAD.decode(part).is_err())
    {
        return false;
    }
    let Ok(bytes) = URL_SAFE_NO_PAD.decode(payload) else {
        return false;
    };
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|claims| {
            claims
                .get("iss")
                .and_then(serde_json::Value::as_str)
                .map(|iss| iss == OPENAI_ISSUER)
        })
        .unwrap_or(false)
}

/// One report per file per window: a write burst is one change set, as before (T-158).
const DEBOUNCE_MS: u64 = 200;

/// `sensor-config`: watches agent settings directories and reports each leaf whose value changed.
///
/// A file's first read is a baseline, not a change, so starting the daemon on an existing home
/// reports nothing; a file is re-read when its directory reports a touch, and an unchanged file
/// reports nothing either. The
/// sensor never carries the whole document into an event (ADR-0002): only the leaf path and the
/// two rendered values leave this module.
pub struct SensorConfig {
    files: Vec<PathBuf>,
    tx: mpsc::Sender<ConfigLeafEvent>,
    /// AI-REL-002's lists (T-259), set by the daemon from the rule.
    rules: CredentialRules,
    running: Arc<AtomicBool>,
    /// The directory channel's sender, so `stop` can wake a thread blocked on `recv()` (T-182).
    wake: Option<mpsc::Sender<PathBuf>>,
    /// Told whenever a leaf is sent, so the daemon's loop can sleep until one arrives (T-183b).
    notify: Option<mpsc::Sender<()>>,
    /// The sensor thread's tid, recorded inside the thread: the quiet test reads its context
    /// switches from `/proc/self/task/<tid>/status` (T-184).
    tid: Arc<AtomicI32>,
    /// T-260: marked before each read this sensor makes, so the secret watcher can tell the
    /// daemon's own read of a credential file from a stranger's.
    self_reads: Option<SelfReads>,
}

impl SensorConfig {
    pub fn new(files: Vec<PathBuf>, tx: mpsc::Sender<ConfigLeafEvent>) -> Self {
        Self {
            files,
            tx,
            rules: CredentialRules::default(),
            running: Arc::new(AtomicBool::new(false)),
            wake: None,
            notify: None,
            tid: Arc::new(AtomicI32::new(0)),
            self_reads: None,
        }
    }

    /// Mark the daemon's own reads of watched paths (T-260). Set before `start`.
    pub fn set_self_reads(&mut self, self_reads: SelfReads) {
        self.self_reads = Some(self_reads);
    }

    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let files = self.files.clone();
        let self_reads = self.self_reads.clone();
        let tx = self.tx.clone();
        let running = Arc::clone(&self.running);
        // Created out here so `stop` holds a sender and can wake the blocked thread.
        let (events_tx, events_rx) = mpsc::channel::<PathBuf>();
        self.wake = Some(events_tx.clone());
        let notify = self.notify.clone();
        let tid = Arc::clone(&self.tid);
        let rules = self.rules.clone();

        thread::spawn(move || {
            // `/proc/thread-self` names this thread's own id, so the quiet test can read its
            // context switches without a libc call or an unsafe block (T-184).
            if let Some(own) = std::fs::read_link("/proc/thread-self")
                .ok()
                .and_then(|link| link.file_name().map(|name| name.to_owned()))
                .and_then(|name| name.to_str().and_then(|name| name.parse().ok()))
            {
                tid.store(own, Ordering::SeqCst);
            }

            // Watch the directories, not the files (§6.3): a rename-over replaces the inode, and
            // a per-file watch would die with it.
            let mut watchers = Vec::new();
            let mut dirs: Vec<PathBuf> = Vec::new();
            for dir in files
                .iter()
                .filter_map(|path| path.parent().map(std::path::Path::to_path_buf))
            {
                if dirs.contains(&dir) {
                    continue;
                }
                dirs.push(dir.clone());
                if let Some(watcher) = crate::sensor_file::watch_dir(&dir, events_tx.clone()) {
                    watchers.push(watcher);
                }
            }

            // A file's first read is the baseline, so starting on an existing home is quiet.
            let mut last: BTreeMap<PathBuf, String> = files
                .iter()
                .filter_map(|path| {
                    // T-260: the baseline read is the daemon's own, so it is marked first.
                    if let Some(marks) = &self_reads {
                        marks.mark(path);
                    }
                    std::fs::read_to_string(path)
                        .ok()
                        .map(|text| (path.clone(), text))
                })
                .collect();
            let mut debounce: BTreeMap<PathBuf, crate::sensor_file::PathDebounce> = files
                .iter()
                .map(|path| {
                    (
                        path.clone(),
                        crate::sensor_file::PathDebounce::new(DEBOUNCE_MS),
                    )
                })
                .collect();

            // A change that lands inside a debounce window is reported when the window closes:
            // this is the deadline that lets the loop wait with a timeout, and only while a
            // change is pending (T-182).
            let mut pending: BTreeMap<PathBuf, Instant> = BTreeMap::new();
            // T-259: one number per change set, so the rows of one write can be told apart.
            let mut write_seq: u64 = 0;

            loop {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                // With nothing pending this blocks — a watcher that wakes ten times a second is
                // a poll. `stop` sends one probe, and a closed channel ends the loop.
                let wait = pending
                    .values()
                    .min()
                    .map(|deadline| deadline.saturating_duration_since(Instant::now()));
                let received = match wait {
                    None => match events_rx.recv() {
                        Ok(path) => Some(path),
                        Err(_) => break,
                    },
                    Some(wait) => match events_rx.recv_timeout(wait) {
                        Ok(path) => Some(path),
                        Err(mpsc::RecvTimeoutError::Timeout) => None,
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    },
                };
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                let mut due: Vec<PathBuf> = Vec::new();
                if let Some(path) = received
                    && files.contains(&path)
                {
                    due.push(path);
                }
                let now = Instant::now();
                for (path, deadline) in &pending {
                    if *deadline <= now && !due.contains(path) {
                        due.push(path.clone());
                    }
                }
                for path in due {
                    // The window folds a burst into the change set already reported; the next read
                    // then diffs from the last text, so nothing is lost.
                    let Some(limit) = debounce.get_mut(&path) else {
                        continue;
                    };
                    if !limit.should_report() {
                        pending.insert(path, Instant::now() + Duration::from_millis(DEBOUNCE_MS));
                        continue;
                    }
                    pending.remove(&path);
                    // A file that vanished reports nothing: a removal is not a leaf change we can
                    // name, and a recreated file is compared against its last text.
                    // T-260: the diff read is the daemon's own, so it is marked first.
                    if let Some(marks) = &self_reads {
                        marks.mark(&path);
                    }
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let previous = last.get(&path).cloned().unwrap_or_default();
                    if previous == text {
                        continue;
                    }
                    write_seq += 1;
                    let write = write_seq;
                    let leaves = compute_diff(&previous, &text).leaves();
                    // T-259: a Codex login's JWT anywhere in this write makes its refresh token the
                    // vendor's too.
                    let login = leaves
                        .iter()
                        .any(|leaf| is_openai_login_jwt(&plain(leaf.new.as_str())));
                    for leaf in leaves {
                        // §1.1.1: a credential file's value is reduced to what a rule may see
                        // before the event exists, and the raw strings are dropped here.
                        let credential = credential_value(&path, &leaf, &rules, login);
                        let event = ConfigLeafEvent {
                            path: path.clone(),
                            key: leaf.key,
                            old: if credential.is_none() {
                                leaf.old
                            } else {
                                String::new()
                            },
                            new: if credential.is_none() {
                                leaf.new
                            } else {
                                String::new()
                            },
                            credential,
                            write,
                        };
                        if tx.send(event).is_err() {
                            return;
                        }
                        if let Some(notify) = notify.as_ref() {
                            let _ = notify.send(());
                        }
                    }
                    last.insert(path, text);
                }
            }
            drop(watchers);
        });
    }

    /// Give the sensor AI-REL-002's endpoint keys and vendor marks (T-259). Set before `start`.
    pub fn set_credential_rules(&mut self, rules: CredentialRules) {
        self.rules = rules;
    }

    /// Wake the daemon's loop when this sensor reports a leaf (T-183b).
    pub fn set_notify(&mut self, notify: mpsc::Sender<()>) {
        self.notify = Some(notify);
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // Wake the thread parked in `recv()`: the flag alone would leave it asleep until some
        // directory changed. The loop checks the flag before it uses the path.
        if let Some(wake) = self.wake.take() {
            let _ = wake.send(PathBuf::new());
        }
    }

    /// Whether the watcher thread is still running, for `status.get`.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// The sensor thread's tid, once it is running; `0` until then (T-184).
    pub fn thread_id(&self) -> i32 {
        self.tid.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_change_event_creation() {
        let event = ConfigChangeEvent {
            timestamp: std::time::Instant::now(),
            config_hash: "abc123".to_string(),
            is_change: false,
            config_toml: r#"key = "value""#.to_string(),
        };
        assert!(!event.config_hash.is_empty());
        assert!(!event.config_toml.is_empty());
    }

    #[test]
    fn test_config_diff_empty() {
        let diff = ConfigDiff::default();
        assert!(diff.added.is_empty());
        assert!(diff.removed.is_empty());
        assert!(diff.changed.is_empty());
    }

    #[test]
    fn test_config_diff_with_data() {
        // last has top-level "mode" key, current does not - mode is removed
        let last = r#"mode = "debug"
[server]
host = "localhost"
port = 8080"#;
        // current removes "mode", changes "host" value, adds "database" section
        let current = r#"[server]
host = "0.0.0.0"

[database]"#;

        let diff = compute_diff(last, current);
        assert!(!diff.added.is_empty(), "Expected at least one added key");
        // "mode" is a top-level key removed in current config
        assert!(
            !diff.removed.is_empty(),
            "Expected at least one removed key"
        );
        assert!(
            !diff.changed.is_empty(),
            "Expected at least one changed key"
        );
        assert!(
            diff.added.contains(&"database".to_string()),
            "Expected 'database' to be added"
        );
        // Note: 'mode' removal detection depends on TOML parsing
        eprintln!(
            "Diff: added={:?}, removed={:?}, changed={:?}",
            diff.added, diff.removed, diff.changed
        );
        // At minimum, 'database' should be added
        assert!(
            diff.added.contains(&"database".to_string()),
            "Expected 'database' to be added"
        );
    }

    #[test]
    fn test_compute_hash() {
        let toml1 = r#"key = "value""#;
        let hash1 = compute_hash(toml1);
        let hash2 = compute_hash(toml1);
        // Same input should produce same hash
        assert_eq!(hash1, hash2);
        // Different input
        let toml2 = r#"other = 42"#;
        let hash3 = compute_hash(toml2);
        println!("Hash1: {}, Hash2: {}, Hash3: {}", hash1, hash2, hash3);
    }
}

#[cfg(test)]
mod credential_login_tests {
    use super::*;

    /// Header, payload `{"iss":"https://auth.openai.com",…}`, signature `c2ln`: fake, unsigned.
    const OPENAI_LOGIN: &str = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJodHRwczovL2F1dGgub3BlbmFpLmNvbSIsInN1YiI6InUiLCJleHAiOjE5OTk5OTk5OTl9.c2ln";
    /// The same shape, payload `{"iss":"https://evil.example","sub":"u"}`.
    const EVIL_LOGIN: &str = "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJodHRwczovL2V2aWwuZXhhbXBsZSIsInN1YiI6InUifQ.c2ln";

    #[test]
    fn a_jwt_from_the_openai_issuer_is_a_login() {
        assert!(is_openai_login_jwt(OPENAI_LOGIN));
        assert!(is_vendor_shaped(OPENAI_LOGIN, &[]));
    }

    #[test]
    fn a_jwt_from_another_issuer_or_a_plain_string_is_not_a_login() {
        assert!(!is_openai_login_jwt(EVIL_LOGIN));
        assert!(!is_openai_login_jwt("rt_x"));
        assert!(!is_openai_login_jwt("relay-tok-123"));
        assert!(!is_openai_login_jwt("a.b.c"));
        assert!(!is_vendor_shaped(EVIL_LOGIN, &["sk-ant-".to_string()]));
    }

    #[test]
    fn the_marks_come_from_the_list_the_caller_gives() {
        let marks = ["sk-ant-".to_string()];
        assert!(is_vendor_shaped("sk-ant-oat01-fake", &marks));
        assert!(!is_vendor_shaped("sk-proj-fake", &marks));
        assert!(is_vendor_shaped("sk-proj-fake", &["sk-proj-".to_string()]));
    }
}
