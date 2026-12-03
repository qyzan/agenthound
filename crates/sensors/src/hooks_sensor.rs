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
