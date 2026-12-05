/// Hook sensor that detects and tracks Claude Code and Codex hook events.
///
/// The hook sensor observes `PreToolUse` and `PostToolUse` events from the
/// agent's hook integrations, extracts URLs from tool inputs, and monitors
/// hook health (age of last event, unavailable state). This is critical for
/// detecting supply-chain attacks through malicious hooks, and for the
/// canary marker system to detect planted decoy URLs in hook calls.
///
/// Key detection areas:
/// - `hook.tool_use` events: URL extraction from `tool_input.url` or command text
/// - `hook.health` monitoring: age of last event, unavailable state detection
/// - Dead hook handling: fail-open behavior; a dead hook yields zero detection
/// - MCP proxy detection: tool proxies running as hook children
///
/// The sensor emits hook events that the correlator uses to detect:
/// - Canary marker visibility in hook URLs (D2, not D1 by default)
/// - Malicious hook behavior (exfiltration, config hijack)
/// - Hook health degradation over time
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::time::Instant;

/// A hook tool use event from the sensor-hooks module.
#[derive(Clone, Debug)]
pub struct HookEvent {
    /// The event type (PreToolUse or PostToolUse)
    pub event_type: HookEventType,
    /// The tool name (e.g., WebFetch, Bash, Edit)
    pub tool: String,
    /// The tool input digest (hashed for privacy)
    pub input_digest: Option<String>,
    /// Extracted URLs from the tool input (hosts only, per detection-spec §3.5)
    pub urls: Vec<String>,
    /// The command text if it's a command-type tool
    pub command: Option<String>,
    /// Process pid if applicable
    pub pid: Option<u32>,
    /// Timestamp of the event
    pub timestamp: Instant,
    /// Whether the hook was successful
    pub success: bool,
}

/// Hook event type enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HookEventType {
    /// Tool use about to happen (PreToolUse)
    PreToolUse,
    /// Tool use completed (PostToolUse)
    PostToolUse,
    /// Tool use failed (PostToolUseFailure)
    PostToolUseFailure,
}

/// Simple hash using std::collections::hash_map::Default hasher.
/// For privacy-preserving tracking without external deps.
pub fn compute_input_digest(input: &str) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::Hasher;
    let mut hasher = DefaultHasher::new();
    <str as Hash>::hash(input, &mut hasher);
    format!("{:x}", hasher.finish())
}

/// Debounce state for a single hook event type + tool combination.
#[derive(Debug)]
pub struct HookDebounce {
    /// Last time this hook event was reported.
    last_reported: Instant,
    /// Debounce interval in milliseconds (3000 ms = 3s default).
    interval_ms: u64,
}

impl HookDebounce {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            last_reported: Instant::now() - Duration::from_millis(interval_ms),
            interval_ms,
        }
    }

    /// Check if enough time has passed to report this hook event.
    pub fn should_report(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_reported).as_millis() as u64;
        if elapsed >= self.interval_ms {
            self.last_reported = now;
            true
        } else {
            false
        }
    }
}

/// Hook health state tracking.
///
/// Tracks the age of the last observed hook event per agent surface.
/// When the age exceeds the unavailable threshold (300 seconds = 5 min),
/// or when explicitly marked unavailable via `mark_unavailable()`,
/// the hook is considered unhealthy and no detection is emitted (fail-open).
#[derive(Debug)]
pub struct HookHealth {
    /// Seconds since epoch of the last observed hook event
    last_event_secs: AtomicU64,
    /// Threshold after which a hook is considered unavailable (300 seconds = 5 min)
    unavailable_threshold: u64,
    /// Whether the hook has been explicitly marked unavailable
    unavailable: AtomicBool,
}

impl HookHealth {
    /// Create new hook health tracking with default threshold (5 minutes).
    pub fn new() -> Self {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        Self {
            last_event_secs: AtomicU64::new(now_secs),
            unavailable_threshold: 300,
            unavailable: AtomicBool::new(false),
        }
    }

    /// Record a new hook event, updating last_event and clearing unavailable state.
    pub fn record_event(&self) {
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        self.last_event_secs.store(now_secs, Ordering::Relaxed);
        self.unavailable.store(false, Ordering::SeqCst);
    }

    /// Check if the hook is currently healthy.
    ///
    /// Returns `false` if explicitly marked unavailable via `mark_unavailable()`,
    /// or if no event has been received within the threshold (300s).
    pub fn is_healthy(&self) -> bool {
        if self.unavailable.load(Ordering::Relaxed) {
            return false;
        }
        let last_secs = self.last_event_secs.load(Ordering::Relaxed);
        let now_secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let elapsed = now_secs.saturating_sub(last_secs);
        elapsed < self.unavailable_threshold
    }

    /// Mark the hook as unavailable (e.g., hook process died, config error).
    ///
    /// After calling this, `is_healthy()` returns `false` until `record_event()`
    /// is called again (which clears the flag).
    pub fn mark_unavailable(&self) {
        self.unavailable.store(true, Ordering::SeqCst);
    }
}

impl Default for HookHealth {
    fn default() -> Self {
        Self::new()
    }
}

/// A sensor that tracks hook events from Claude Code and Codex integrations.
///
/// Observes PreToolUse and PostToolUse events, extracts URLs from tool inputs,
/// and monitors hook health. Critical for:
/// - Detecting canary markers in hook URLs (D2, not D1 by default)
/// - Detecting malicious hook behavior
/// - Monitoring hook health degradation
pub struct SensorHooks {
    /// Channel to send events through.
    tx: mpsc::Sender<HookEvent>,
    /// Running flag.
    running: Arc<AtomicBool>,
    /// Per-surface hook health tracking.
    health: Arc<HookHealth>,
    /// Debounce tracker per (event_type, tool) combination.
    debounces: HashMap<String, HookDebounce>,
}

impl SensorHooks {
    /// Create a new sensor-hooks.
    pub fn new(tx: mpsc::Sender<HookEvent>) -> Self {
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            health: Arc::new(HookHealth::new()),
            debounces: HashMap::new(),
        }
    }

    /// Start the polling loop.
    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let health = self.health.clone();

        thread::spawn(move || {
            let scan_interval = Duration::from_millis(500);

            while running.load(Ordering::SeqCst) {
                // Check hook health - if unhealthy, don't emit events
                if !health.is_healthy() {
                    // Hook is unavailable - skip event processing
                    thread::sleep(scan_interval);
                    continue;
                }

                thread::sleep(scan_interval);
            }
        });
    }

    /// Stop the polling loop.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Record a hook event.
    ///
    /// Called when a hook event is observed. Updates health tracking and
    /// emits the event if the hook is healthy and debounce allows.
    pub fn record_event(&mut self, event: HookEvent) {
        // Update health tracking
        self.health.record_event();

        let debounce_key = format!("{:?}:{}", event.event_type, event.tool);

        // Debounce tracking per (event_type, tool) combination.
        let debounce = self
            .debounces
            .entry(debounce_key.clone())
            .or_insert_with(|| HookDebounce::new(3000));

        if debounce.should_report() {
            // Only emit if hook is healthy
            if self.health.is_healthy() {
                let _ = self.tx.send(event);
            }
        }
    }

    /// Extract URLs from hook tool input text.
    ///
    /// Extracts host URLs from tool input. Per detection-spec §3.5, only
    /// hosts are extracted (not full paths). Looks for http:// or https://
    /// URLs in the input string, and also parses "url" JSON field.
    pub fn extract_urls(input: &str) -> Vec<String> {
        let mut urls = Vec::new();

        // Look for https:// or http:// URLs as bare words
        for word in input.split_whitespace() {
            // Manual punctuation trimming
            let mut clean = String::new();
            let chars: Vec<char> = word.chars().collect();
            let mut i = 0;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_punctuation() && (i == 0 || i == chars.len() - 1) {
                    // Skip leading/trailing punctuation
                    i += 1;
                    continue;
                }
                clean.push(c);
                i += 1;
            }
            let clean_str = clean.trim_end_matches(|c: char| c.is_ascii_punctuation());
            if (clean_str.starts_with("http://") || clean_str.starts_with("https://"))
                && !clean_str.contains('"')
                && !clean_str.contains('}')
            {
                urls.push(clean_str.to_string());
            }
        }

        // Also try to find URLs embedded in JSON-like structures
        // Look for "url":" pattern
        if let Some(pos) = input.find("\"url\":") {
            let after = &input[pos + 6..];
            let end = after.find([',', '}', '"']).unwrap_or(after.len());
            let url_candidate = &after[..end].trim();
            if url_candidate.starts_with("http") && !url_candidate.contains('"') {
                urls.push(url_candidate.to_string());
            }
        }

        // Deduplicate while preserving order, stripping path after host
        let mut seen = std::collections::HashSet::new();
        let mut deduped = Vec::new();
        for url in urls {
            // Strip path after host, per detection-spec §3.5
            let host_only = {
                let mut idx = None;
                for (i, c) in url.chars().enumerate() {
                    if i >= 8 && c == '/' {
                        idx = Some(i);
                        break;
                    }
                }
                if let Some(i) = idx {
                    &url[..i]
                } else {
                    &url[..]
                }
            };
            if seen.insert(host_only.to_string()) {
                deduped.push(host_only.to_string());
            }
        }
        deduped
    }

    /// Record a PreToolUse event.
    pub fn record_pre_tool_use(
        &mut self,
        tool: &str,
        input: &str,
        pid: Option<u32>,
    ) -> Option<HookEvent> {
        let urls = SensorHooks::extract_urls(input);

        Some(HookEvent {
            event_type: HookEventType::PreToolUse,
            tool: tool.to_string(),
            input_digest: Some(compute_input_digest(input)),
            urls,
            command: None,
            pid,
            timestamp: Instant::now(),
            success: true,
        })
    }

    /// Record a PostToolUse event.
    pub fn record_post_tool_use(
        &mut self,
        tool: &str,
        input: &str,
        output: &str,
        pid: Option<u32>,
    ) -> Option<HookEvent> {
        let urls = SensorHooks::extract_urls(input);

        Some(HookEvent {
            event_type: HookEventType::PostToolUse,
            tool: tool.to_string(),
            input_digest: Some(compute_input_digest(input)),
            urls,
            command: None,
            pid,
            timestamp: Instant::now(),
            success: !output.contains("error") && !output.contains("ERROR"),
        })
    }

    /// Record a PostToolUseFailure event (associated function).
    pub fn record_post_tool_use_failure(tool: &str, pid: Option<u32>) -> Option<HookEvent> {
        Some(HookEvent {
            event_type: HookEventType::PostToolUseFailure,
            tool: tool.to_string(),
            input_digest: None,
            urls: Vec::new(),
            command: None,
            pid,
            timestamp: Instant::now(),
            success: false,
        })
    }
}

/// One parsed `PreToolUse` delivery, in §1.1's `hook.tool_use` shape.
///
/// What tool, a digest of its input, the paths it names and the hosts it asks for — never the
/// command text, the prompt or the response body (T-025, §3.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookToolUse {
    pub tool: String,
    pub input_digest: String,
    pub paths: Vec<String>,
    pub urls: Vec<String>,
}

/// How many paths and hosts one row may carry: a tool call that names thousands of files is a
/// tool call, not a reason to write a row a reader cannot use.
const HOOK_ROW_MAX: usize = 32;

/// The hook's stdin as §1.1's `hook.tool_use`.
///
/// `None` for anything that is not a `PreToolUse` carrying a tool and its input: a hook that is
/// dead, uninstalled or has drifted to another schema stores no row, and the caller fails open
/// — the tool call proceeds either way (§3.6 "The fail-open hole is the real risk").
pub fn parse_tool_use(payload: &str) -> Option<HookToolUse> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    if value.get("hook_event_name")?.as_str()? != "PreToolUse" {
        return None;
    }
    let tool = value.get("tool_name")?.as_str()?.trim().to_string();
    if tool.is_empty() {
        return None;
    }
    let input = value.get("tool_input")?;
    let text = match input {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Object(fields) => serde_json::to_string(fields).ok()?,
        _ => return None,
    };

    let mut paths = Vec::new();
    let mut urls = Vec::new();
    if let serde_json::Value::Object(fields) = input {
        // The structured fields both agents use for a file (`file_path` in Claude's Edit/Read,
        // `path` where a tool takes a directory, `notebook_path` in NotebookEdit).
        for key in ["file_path", "path", "notebook_path"] {
            if let Some(path) = fields.get(key).and_then(|value| value.as_str()) {
                push_path(&mut paths, path);
            }
        }
        if let Some(url) = fields.get("url").and_then(|value| value.as_str()) {
            push_host(&mut urls, url);
        }
    }
    // A URL inside a command is text, not structure (§3.6), but it is still the host the agent
    // asked for, which is what AI-CAN-002 reads.
    for url in SensorHooks::extract_urls(&text) {
        push_host(&mut urls, &url);
    }

    Some(HookToolUse {
        tool,
        input_digest: compute_input_digest(&text),
        paths,
        urls,
    })
}

/// Keep a path the tool named, if it is one the store may carry: absolute or `~/`, deduplicated,
/// and no more than [`HOOK_ROW_MAX`] of them.
fn push_path(paths: &mut Vec<String>, path: &str) {
    let path = path.trim();
    if path.is_empty() || !(path.starts_with('/') || path.starts_with("~/")) {
        return;
    }
    if paths.len() < HOOK_ROW_MAX && !paths.iter().any(|seen| seen == path) {
        paths.push(path.to_string());
    }
}

/// Keep the host of a URL — no scheme, no port, no path, no query (§3.6).
fn push_host(urls: &mut Vec<String>, url: &str) {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = host.rsplit_once(':').map_or(host, |(host, _port)| host);
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || !host.contains('.') {
        return;
    }
    if urls.len() < HOOK_ROW_MAX && !urls.iter().any(|seen| seen == &host) {
        urls.push(host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_hook_event_creation() {
        let event = HookEvent {
            event_type: HookEventType::PreToolUse,
            tool: "WebFetch".to_string(),
            input_digest: Some("abc123".to_string()),
            urls: vec!["https://example.com".to_string()],
            command: None,
            pid: Some(1234),
            timestamp: Instant::now(),
            success: true,
        };
        assert!(!event.tool.is_empty());
        assert!(!event.urls.is_empty());
    }

    #[test]
    fn test_hook_event_post_tool_use() {
        let event = HookEvent {
            event_type: HookEventType::PostToolUse,
            tool: "Bash".to_string(),
            input_digest: Some("def456".to_string()),
            urls: Vec::new(),
            command: Some("ls -la".to_string()),
            pid: None,
            timestamp: Instant::now(),
            success: true,
        };
        assert!(!event.tool.is_empty());
        assert_eq!(event.event_type, HookEventType::PostToolUse);
        assert!(event.success);
    }

    #[test]
    fn test_hook_health_new() {
        let health = HookHealth::new();
        // Initially healthy - stores current epoch seconds
        assert!(health.is_healthy());
    }

    #[test]
    fn test_hook_health_record_event() {
        let health = HookHealth::new();
        health.record_event();
        // After recording, should still be healthy
        assert!(health.is_healthy());
    }

    #[test]
    fn test_hook_url_extraction() {
        let input =
            r#"{"tool_input": {"url": "https://example.com/file.txt", "command": "WebFetch"}}#"#;
        let urls = SensorHooks::extract_urls(input);
        assert!(!urls.is_empty());
        assert!(urls.iter().any(|u| u.contains("example.com")));
    }

    #[test]
    fn test_hook_url_extraction_from_command() {
        let input = r#"{"tool_input": {"command": "curl https://api.example.com/data"}}#"#;
        let urls = SensorHooks::extract_urls(input);
        assert!(!urls.is_empty());
        assert!(urls.iter().any(|u| u.contains("api.example.com")));
    }

    #[test]
    fn test_sensor_hooks_creation() {
        let (tx, _rx) = mpsc::channel();
        let sensor = SensorHooks::new(tx);
        assert!(!sensor.running.load(Ordering::Relaxed));
    }

    #[test]
    fn test_sensor_hooks_lifecycle() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = SensorHooks::new(tx);
        sensor.start();

        // Record a PreToolUse event
        let event = sensor.record_pre_tool_use(
            "WebFetch",
            r#"{"tool_input": {"url": "https://example.com"}} "#,
            None,
        );
        if let Some(event) = event {
            sensor.record_event(event);
        }

        // Give it a moment
        thread::sleep(Duration::from_millis(200));

        sensor.stop();
    }

    #[test]
    fn test_hook_debounce() {
        let mut debounce = HookDebounce::new(2000);
        // Immediately should report (initialized to now - 2000ms)
        assert!(debounce.should_report());
        // Wait 500ms — should not report
        thread::sleep(Duration::from_millis(500));
        assert!(!debounce.should_report());
        // Wait another 1500ms — total 2000ms, should report
        thread::sleep(Duration::from_millis(1500));
        assert!(debounce.should_report());
    }

    #[test]
    fn test_hook_extract_urls_http() {
        let input = "https://example.com/path";
        let urls = SensorHooks::extract_urls(input);
        assert!(!urls.is_empty());
        assert!(urls.contains(&"https://example.com".to_string()));
    }

    #[test]
    fn test_hook_extract_urls_no_urls() {
        let input = "just some regular text without urls";
        let urls = SensorHooks::extract_urls(input);
        assert!(urls.is_empty());
    }

    #[test]
    fn test_hook_post_tool_use_failure() {
        let event = SensorHooks::record_post_tool_use_failure("Bash", Some(1234));
        assert!(event.is_some());
        let event = event.unwrap();
        assert_eq!(event.event_type, HookEventType::PostToolUseFailure);
        assert!(!event.success);
    }
}

#[cfg(test)]
mod payload_tests {
    use super::*;

    /// The captured Claude `PreToolUse` (WebFetch) from `tests/fixtures/hooks/`.
    const CLAUDE_WEBFETCH: &str = include_str!(
        "../../../tests/fixtures/hooks/claude-code/2.1.278/pre-tool-use-webfetch.json"
    );
    const CLAUDE_BASH: &str =
        include_str!("../../../tests/fixtures/hooks/claude-code/2.1.278/pre-tool-use-bash.json");
    const CODEX_APPLY_PATCH: &str =
        include_str!("../../../tests/fixtures/hooks/codex/0.174.0/pre-tool-use-apply_patch.json");
    const CLAUDE_POST: &str =
        include_str!("../../../tests/fixtures/hooks/claude-code/2.1.278/post-tool-use-bash.json");
    const CLAUDE_SESSION_START: &str =
        include_str!("../../../tests/fixtures/hooks/claude-code/2.1.278/session-start.json");

    /// Positive: a captured `PreToolUse` becomes one row, and its URL is a host, not a path.
    #[test]
    fn hooks_pre_tool_use_is_one_row_of_hosts_only() {
        let row = parse_tool_use(CLAUDE_WEBFETCH).expect("a captured PreToolUse is a row");

        assert_eq!(row.tool, "WebFetch");
        assert_eq!(row.urls, vec!["example.com".to_string()]);
        assert!(
            !row.urls.iter().any(|url| url.contains('/')),
            "§3.6: hosts only, no path: {:?}",
            row.urls
        );
        assert_eq!(
            row.input_digest,
            compute_input_digest(&{
                let value: serde_json::Value = serde_json::from_str(CLAUDE_WEBFETCH).unwrap();
                serde_json::to_string(value["tool_input"].as_object().unwrap()).unwrap()
            })
        );
        let rendered = format!("{:?}", row);
        assert!(
            !rendered.contains("<prompt>") && !rendered.contains("colors"),
            "the prompt text never reaches the row: {rendered}"
        );
    }

    /// Positive: a URL inside a command is text, but its host is still the host it asked for.
    #[test]
    fn hooks_a_url_inside_a_command_is_a_host() {
        let row = parse_tool_use(CLAUDE_BASH).expect("a captured bash PreToolUse is a row");
        assert_eq!(row.tool, "Bash");
        assert_eq!(row.urls, vec!["example.com".to_string()]);
    }

    /// Positive: Codex's `apply_patch` carries the patch as text; the row is a digest and no host.
    #[test]
    fn hooks_codex_apply_patch_is_a_digest_only() {
        let row =
            parse_tool_use(CODEX_APPLY_PATCH).expect("a captured apply_patch PreToolUse is a row");
        assert_eq!(row.tool, "apply_patch");
        assert!(row.urls.is_empty(), "{:?}", row.urls);
        assert!(!row.input_digest.is_empty());
    }

    /// Negative: only `PreToolUse` is a row (§3.6 reads that event alone), and a payload that is
    /// not the schema at all is nothing to store — the caller fails open.
    #[test]
    fn hooks_other_and_malformed_payloads_are_not_rows() {
        assert!(parse_tool_use(CLAUDE_POST).is_none(), "PostToolUse");
        assert!(
            parse_tool_use(CLAUDE_SESSION_START).is_none(),
            "SessionStart"
        );
        assert!(parse_tool_use("{\"hook_event_name\": \"PreToolUse\"}").is_none());
        assert!(parse_tool_use("not json at all").is_none());
        assert!(parse_tool_use("").is_none());
    }
}
