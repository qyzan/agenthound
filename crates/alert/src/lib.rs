//! Alert envelope, sink adapters, spool, and dead-man switch.

use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::time::Instant;

// ---------------------------------------------------------------------------
// Core types
// ---------------------------------------------------------------------------

pub const ENVELOPE_SCHEMA: &str = "agenthound.alert/v1";

static MONO_START: OnceLock<Instant> = OnceLock::new();

#[allow(clippy::cast_possible_truncation)]
fn get_mono() -> u64 {
    let start = MONO_START.get_or_init(Instant::now);
    start.elapsed().as_millis() as u64
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    #[default]
    Low,
    Medium,
    High,
    Critical,
}

impl Severity {
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Low => "low",
            Severity::Medium => "medium",
            Severity::High => "high",
            Severity::Critical => "critical",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Confidence {
    #[default]
    Possible,
    Likely,
    Certain,
}

impl Confidence {
    pub fn as_str(&self) -> &'static str {
        match self {
            Confidence::Possible => "possible",
            Confidence::Likely => "likely",
            Confidence::Certain => "certain",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PrivacyLevel {
    #[default]
    Minimal,
    Standard,
    Verbose,
}

/// Failure status for a sink delivery attempt (§8 reliability).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeliveryStatus {
    /// 5xx or timeout — retry the backoff ladder (1s, 5s, 30s, 2min, 10min).
    Retryable,
    /// 4xx — misconfigured sink, no retry; mark and surface locally once.
    Misconfigured,
}

impl PrivacyLevel {
    pub fn as_str(&self) -> &'static str {
        match self {
            PrivacyLevel::Minimal => "minimal",
            PrivacyLevel::Standard => "standard",
            PrivacyLevel::Verbose => "verbose",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleRef {
    pub id: String,
    pub version: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentInfo {
    pub family: String,
    pub version: String,
    pub install: String,
    pub binary_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubjectInfo {
    pub kind: String,
    pub value: String,
    pub first_seen: String,
    pub allowlisted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MachineInfo {
    pub host: String,
    pub os: String,
    pub ah_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEnvelope {
    pub schema: String,
    pub alert_id: String,
    pub incident_id: String,
    pub created_at: String,
    pub severity: Severity,
    pub score: u32,
    pub tier: String,
    pub confidence: Confidence,
    pub rule: RuleRef,
    pub title: String,
    pub agent: AgentInfo,
    pub subject: SubjectInfo,
    pub evidence: Vec<String>,
    pub actions: Vec<String>,
    pub privacy: PrivacyLevel,
    pub machine: MachineInfo,
}

// ---------------------------------------------------------------------------
// FiveLineContract
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct FiveLineContract {
    pub what_happened: String,
    pub who: String,
    pub r#where: String,
    pub why: String,
    pub do_next: String,
}

/// Fold the line breaks inside one field, keeping the text.
///
/// The five-line contract (§4) is five lines: a value carrying `\n` used to add a sixth, so the
/// alert no longer looked like the format the user learned. The break becomes a visible `⏎`
/// marker instead of being dropped.
pub fn single_line(value: &str) -> String {
    value.replace("\r\n", " \u{23ce} ").replace(
        [
            '\r', '\n', '\u{0b}', '\u{0c}', '\u{85}', '\u{2028}', '\u{2029}',
        ],
        " \u{23ce} ",
    )
}

pub fn render_five_lines(contract: &FiveLineContract) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}",
        single_line(&contract.what_happened),
        single_line(&contract.who),
        single_line(&contract.r#where),
        single_line(&contract.why),
        single_line(&contract.do_next)
    )
}

// ---------------------------------------------------------------------------
// FileSink
// ---------------------------------------------------------------------------

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// `docs/alerting.md` §8.1: the audit file rotates at 10 MB.
pub const FILE_MAX_BYTES: u64 = 10 * 1024 * 1024;
/// §8.1: a rotated file goes once its newest alert is past §8's incident window.
pub const FILE_KEEP_SECONDS: i64 = 90 * 86_400;
/// §8.1: aging is a daily question, so a sweep inside a day of the last one does nothing.
pub const FILE_SWEEP_SECONDS: i64 = 86_400;
/// How much of the tail a sweep reads to find a rotated file's newest alert.
const FILE_TAIL_BYTES: u64 = 64 * 1024;

/// §8.1's limits, injectable so a test does not have to write ten megabytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileLimits {
    pub max_bytes: u64,
    pub keep_seconds: i64,
}

impl Default for FileLimits {
    fn default() -> Self {
        Self {
            max_bytes: FILE_MAX_BYTES,
            keep_seconds: FILE_KEEP_SECONDS,
        }
    }
}

pub struct FileSink {
    path: PathBuf,
    limits: FileLimits,
    /// The unix second of the last aging pass; `None` until the first sweep.
    last_sweep: Option<i64>,
}

impl FileSink {
    pub fn new(path: &Path) -> Result<Self, String> {
        Self::with_limits(path, FileLimits::default())
    }

    pub fn with_limits(path: &Path, limits: FileLimits) -> Result<Self, String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        Ok(Self {
            path: path.to_path_buf(),
            limits,
            last_sweep: None,
        })
    }

    pub fn limits(&self) -> FileLimits {
        self.limits
    }

    /// `alerts.jsonl.N`, beside the current file.
    pub fn rotated(&self, index: u32) -> PathBuf {
        let mut name = self.path.as_os_str().to_os_string();
        name.push(format!(".{index}"));
        PathBuf::from(name)
    }

    /// §8.1: write, flush, and rotate if the line just written crossed the limit.
    ///
    /// A rotation that fails is not an alert failure: the line is already in the current file, so
    /// the next write tries again and nothing is lost to a full disk or a read-only moment.
    pub fn write_alert(&mut self, envelope: &AlertEnvelope) -> Result<(), String> {
        let json = serde_json::to_string(envelope).map_err(|e| e.to_string())?;
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&self.path).map_err(|e| e.to_string())?;
        writeln!(file, "{json}").map_err(|e| e.to_string())?;
        // §8.1: the line is on disk before anything moves it.
        file.flush().map_err(|e| e.to_string())?;
        file.sync_data().map_err(|e| e.to_string())?;
        let size = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        drop(file);
        if size > self.limits.max_bytes
            && let Err(error) = self.rotate()
        {
            eprintln!("agenthound: the alert file was not rotated: {error}");
        }
        Ok(())
    }

    /// §8.1's rotation: the current file becomes `.1`, and every rotated file steps up by one.
    fn rotate(&self) -> Result<(), String> {
        let mut highest = 0;
        while self.rotated(highest + 1).exists() {
            highest += 1;
        }
        for index in (1..=highest).rev() {
            let from = self.rotated(index);
            if from.exists() {
                std::fs::rename(&from, self.rotated(index + 1)).map_err(|e| e.to_string())?;
            }
        }
        std::fs::rename(&self.path, self.rotated(1)).map_err(|e| e.to_string())
    }

    /// §8.1's aging, at `now_unix`: a rotated file whose newest alert is past the window goes.
    ///
    /// The newest alert is the `created_at` of the file's last line — the file is append-only, so
    /// that line is the newest — and never the file's mtime. A file whose last line cannot be read
    /// or parsed is kept: retention never deletes on doubt. The current file is never touched.
    /// A pass inside `FILE_SWEEP_SECONDS` of the last one does nothing, so this is a daily
    /// question and not a tick.
    pub fn sweep(&mut self, now_unix: i64) {
        if self
            .last_sweep
            .is_some_and(|last| now_unix.saturating_sub(last) < FILE_SWEEP_SECONDS)
        {
            return;
        }
        self.last_sweep = Some(now_unix);
        let cutoff = now_unix.saturating_sub(self.limits.keep_seconds);
        for index in 1..=self.highest_rotated() {
            let path = self.rotated(index);
            if !path.exists() {
                continue;
            }
            let Some(newest) = newest_created_at(&path) else {
                continue;
            };
            if newest < cutoff {
                // A deletion that fails is tried again at the next pass, never forced.
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    fn highest_rotated(&self) -> u32 {
        let mut highest = 0;
        while self.rotated(highest + 1).exists() {
            highest += 1;
        }
        highest
    }
}

/// The `created_at` of a file's last line, or `None` when it cannot be read or parsed.
fn newest_created_at(path: &Path) -> Option<i64> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let from = len.saturating_sub(FILE_TAIL_BYTES);
    if from > 0 {
        file.seek(SeekFrom::Start(from)).ok()?;
    }
    let mut tail = String::new();
    file.read_to_string(&mut tail).ok()?;
    let last = tail.lines().rfind(|line| !line.trim().is_empty())?;
    let value: serde_json::Value = serde_json::from_str(last).ok()?;
    parse_created_at(value.get("created_at")?.as_str()?)
}

/// RFC 3339 UTC to a unix second. The envelope writes `Z`; an explicit zero offset is accepted.
fn parse_created_at(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes.get(4)? != &b'-'
        || bytes.get(7)? != &b'-'
        || bytes.get(10)? != &b'T'
    {
        return None;
    }
    let number = |from: usize, to: usize| -> Option<i64> { text.get(from..to)?.parse().ok() };
    let year = number(0, 4)?;
    let month = number(5, 7)?;
    let day = number(8, 10)?;
    let hour = number(11, 13)?;
    let minute = number(14, 16)?;
    let second = number(17, 19)?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // `2026-12-05T22:49:51.085Z`: the fraction is ignored and the zone must be UTC.
    let mut zone = text.get(19..)?;
    if let Some(fraction) = zone.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        zone = fraction.get(digits..)?;
    }
    let offset = match zone {
        "Z" | "+00:00" | "-00:00" => 0,
        _ => return None,
    };
    let days = days_from_civil(year, month, day);
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second - offset)
}

/// Days since 1970-01-01 (Howard Hinnant's civil date algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (month + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

// ---------------------------------------------------------------------------
// Sink adapters
// ---------------------------------------------------------------------------

pub struct WebhookSink {
    pub url: String,
    pub secret: Option<String>,
    pub format: String,
    pub privacy: PrivacyLevel,
}

impl WebhookSink {
    pub fn new(url: &str) -> Self {
        Self {
            url: url.to_string(),
            secret: None,
            format: "json".to_string(),
            privacy: PrivacyLevel::Minimal,
        }
    }

    pub fn render(&self, envelope: &AlertEnvelope) -> String {
        if envelope.privacy == PrivacyLevel::Minimal {
            // Filtered envelope at minimal privacy
            let filtered = serde_json::json!({
                "schema": envelope.schema,
                "alert_id": envelope.alert_id,
                "incident_id": envelope.incident_id,
                "created_at": envelope.created_at,
                "severity": envelope.severity,
                "score": envelope.score,
                "tier": envelope.tier,
                "confidence": envelope.confidence,
                "rule": { "id": envelope.rule.id, "version": envelope.rule.version },
                "title": envelope.title,
                "agent": { "family": envelope.agent.family, "version": envelope.agent.version },
                "subject": { "kind": envelope.subject.kind, "value": subject_value(envelope), "first_seen": envelope.subject.first_seen, "allowlisted": envelope.subject.allowlisted },
                "evidence_count": envelope.evidence.len(),
                "privacy": envelope.privacy,
                "machine": { "host": envelope.machine.host, "os": envelope.machine.os, "ah_version": envelope.machine.ah_version },
            });
            serde_json::to_string_pretty(&filtered).unwrap_or_default()
        } else {
            serde_json::to_string_pretty(envelope).unwrap_or_default()
        }
    }
}

pub struct SlackSink {
    pub webhook: String,
    pub privacy: PrivacyLevel,
}

impl SlackSink {
    pub fn new(url: &str) -> Self {
        Self {
            webhook: url.to_string(),
            privacy: PrivacyLevel::Minimal,
        }
    }

    pub fn render(&self, envelope: &AlertEnvelope) -> String {
        self.payload(envelope).to_string()
    }

    /// The Block Kit payload as data.
    ///
    /// Built as `Value` so the serializer escapes the subject and every other field: a subject
    /// containing `"`, `\` or a control character used to produce invalid JSON when it was
    /// formatted into a JSON string by hand.
    pub fn payload(&self, envelope: &AlertEnvelope) -> serde_json::Value {
        let install = if envelope.privacy == PrivacyLevel::Minimal {
            "user".to_string()
        } else {
            envelope.agent.install.clone()
        };
        let five_line = format!(
            "who:    {} {} ({})\nwhere:  {} (first seen {})\nwhy:    {} · evidence {}\nnext:   {}",
            single_line(&envelope.agent.family),
            single_line(&envelope.agent.version),
            single_line(&install),
            single_line(&subject_value(envelope)),
            single_line(&envelope.subject.first_seen),
            single_line(&envelope.rule.id),
            envelope.evidence.len(),
            single_line(&envelope.actions.join(", "))
        );
        let title = single_line(&format!(
            "{} · {}",
            envelope.severity.as_str().to_uppercase(),
            envelope.rule.id
        ));
        let context = format!(
            "evidence {} events · host {} · agenthound {}",
            envelope.evidence.len(),
            single_line(&envelope.machine.host),
            single_line(&envelope.machine.ah_version)
        );

        serde_json::json!({
            "blocks": [
                {"type": "header", "text": {"type": "plain_text", "text": title}},
                {"type": "section", "text": {"type": "mrkdwn", "text": five_line}},
                {
                    "type": "context",
                    "elements": [{"type": "mrkdwn", "text": context}]
                }
            ]
        })
    }
}

pub struct TelegramSink {
    pub token: String,
    pub chat_id: String,
    pub privacy: PrivacyLevel,
}

impl TelegramSink {
    pub fn new(token: &str, chat_id: &str) -> Self {
        Self {
            token: token.to_string(),
            chat_id: chat_id.to_string(),
            privacy: PrivacyLevel::Minimal,
        }
    }

    pub fn render(&self, envelope: &AlertEnvelope) -> String {
        let severity_emoji = match envelope.severity {
            Severity::Critical => "🔴",
            Severity::High => "🟠",
            Severity::Medium => "🟡",
            Severity::Low => "🟢",
        };
        let install = if envelope.privacy == PrivacyLevel::Minimal {
            "user".to_string()
        } else {
            envelope.agent.install.clone()
        };
        let five_line = format!(
            "who:    {} {} ({})\nwhere:  {} (first seen {} ago)\nwhy:    {} · {}\nnext:   {}",
            single_line(&envelope.agent.family),
            single_line(&envelope.agent.version),
            single_line(&install),
            single_line(&subject_value(envelope)),
            single_line(&envelope.subject.first_seen),
            single_line(&envelope.rule.id),
            envelope.evidence.len(),
            single_line(&envelope.actions.join(", "))
        );
        format!(
            "{} {} · {}\n{}\n\n{}",
            severity_emoji,
            envelope.severity.as_str().to_uppercase(),
            single_line(&envelope.rule.id),
            single_line(&envelope.title),
            five_line
        )
    }
}

/// §6: at `minimal` a path subject travels as its class, never as the path itself.
fn subject_value(envelope: &AlertEnvelope) -> String {
    if envelope.privacy == PrivacyLevel::Minimal && envelope.subject.kind == "path" {
        path_class(&envelope.subject.value).to_string()
    } else {
        envelope.subject.value.clone()
    }
}

/// The class §6 lets leave the machine for a path subject: a credential store is
/// `secret-scope`, anything else the daemon reports as a path is `config`.
fn path_class(value: &str) -> &'static str {
    let name = value
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(value)
        .to_ascii_lowercase();
    let secret = name.starts_with(".env")
        || name.ends_with(".key")
        || name.ends_with(".pem")
        || name.ends_with(".p12")
        || name.ends_with(".pfx")
        || matches!(
            name.as_str(),
            ".credentials.json"
                | "auth.json"
                | "credentials.json"
                | ".netrc"
                | ".npmrc"
                | ".pgpass"
                | "id_rsa"
                | "id_dsa"
                | "id_ecdsa"
                | "id_ed25519"
        );
    if secret { "secret-scope" } else { "config" }
}

// ---------------------------------------------------------------------------
// render_template
// ---------------------------------------------------------------------------

pub fn render_template(template: &str, envelope: &AlertEnvelope) -> String {
    let mut result = template.to_string();
    result = result.replace("{{schema}}", &envelope.schema);
    result = result.replace("{{alert_id}}", &envelope.alert_id);
    result = result.replace("{{incident_id}}", &envelope.incident_id);
    result = result.replace("{{created_at}}", &envelope.created_at);
    result = result.replace("{{severity}}", envelope.severity.as_str());
    result = result.replace("{{score}}", &envelope.score.to_string());
    result = result.replace("{{tier}}", &envelope.tier);
    result = result.replace("{{confidence}}", envelope.confidence.as_str());
    result = result.replace("{{rule_id}}", &envelope.rule.id);
    result = result.replace("{{title}}", &envelope.title);
    result = result.replace("{{agent_family}}", &envelope.agent.family);
    result = result.replace("{{agent_version}}", &envelope.agent.version);
    result = result.replace("{{agent_install}}", &envelope.agent.install);
    result = result.replace("{{subject_value}}", &envelope.subject.value);
    result = result.replace("{{subject_first_seen}}", &envelope.subject.first_seen);
    result = result.replace("{{evidence_count}}", &envelope.evidence.len().to_string());
    result = result.replace("{{actions}}", &envelope.actions.join(", "));
    result = result.replace("{{machine_host}}", &envelope.machine.host);
    result = result.replace("{{machine_os}}", &envelope.machine.os);
    result = result.replace("{{machine_ah_version}}", &envelope.machine.ah_version);
    result = result.replace("{{privacy}}", envelope.privacy.as_str());
    result
}

// ---------------------------------------------------------------------------
// HMAC
// ---------------------------------------------------------------------------

use hmac::{Hmac, Mac};
use sha2::Sha256;

pub fn hmac_sign(secret: &str, timestamp: &str, body: &str) -> String {
    type HmacSha256 = Hmac<Sha256>;
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC init failed");
    // Per docs/alerting.md §9: HMAC-SHA256(secret, ts + "." + body)
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body.as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

pub fn hmac_headers(secret: &str, timestamp: &str, body: &str) -> Vec<(String, String)> {
    let sig = hmac_sign(secret, timestamp, body);
    vec![
        ("X-AgentHound-Timestamp".to_string(), timestamp.to_string()),
        (
            "X-AgentHound-Signature".to_string(),
            format!("sha256={}", sig),
        ),
    ]
}

// ---------------------------------------------------------------------------
// Spool
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct SpoolConfig {
    pub max_total_bytes: u64,
    /// Per-sink exponential-backoff ladder: 1s, 5s, 30s, 2min, 10min (5 attempts),
    /// then parked (visible state, not hidden). Defaults used if fewer entries provided.
    pub retry_ladder: Vec<u64>,
    pub dead_man_interval_mono: Option<u64>,
    pub dead_man_url: Option<String>,
    pub dead_man_secret: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SpoolEntry {
    pub envelope: AlertEnvelope,
    pub attempts: u32,
    pub next_retry_mono: u64,
    pub last_failure_mono: Option<u64>,
    pub delivery_status: DeliveryStatus,
}

#[derive(Debug)]
pub struct BoundedSpool {
    pub config: SpoolConfig,
    pub entries: Vec<SpoolEntry>,
    pub total_bytes: u64,
    pub dead_man_last_heartbeat: u64,
    /// Set when the spool cap (32 MB) was exceeded and a critical could not be
    /// dropped; logged as `delivery_incomplete` and sent later (§8).
    pub delivery_incomplete: bool,
}

impl BoundedSpool {
    pub fn new(config: SpoolConfig) -> Self {
        Self {
            config,
            entries: Vec::new(),
            total_bytes: 0,
            dead_man_last_heartbeat: 0,
            delivery_incomplete: false,
        }
    }

    pub fn enqueue(&mut self, envelope: AlertEnvelope) -> Result<(), String> {
        // Estimate entry size for spool cap tracking (docs §8: 32 MB cap)
        let entry_size = serde_json::to_string(&envelope)
            .map(|s| s.len() as u64)
            .unwrap_or(0);

        let is_critical = envelope.severity == Severity::Critical;

        // Enforce 32 MB cap: drop oldest low/medium entries first.
        // Criticals are never silently dropped.
        while self.total_bytes + entry_size > self.config.max_total_bytes && self.total_bytes > 0 {
            // Find the oldest low/medium entry (lowest index = oldest).
            let drop_idx = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| matches!(e.envelope.severity, Severity::Low | Severity::Medium))
                .map(|(i, _)| i)
                .next();

            if let Some(idx) = drop_idx {
                let dropped_size = serde_json::to_string(&self.entries[idx].envelope)
                    .map(|s| s.len() as u64)
                    .unwrap_or(0);
                self.entries.remove(idx);
                self.total_bytes = self.total_bytes.saturating_sub(dropped_size);
            } else {
                // No low/medium entries to drop — criticals are never dropped silently.
                // If the incoming entry is critical, enqueue it anyway (over cap)
                // and mark delivery_incomplete for later retry.
                if is_critical {
                    self.delivery_incomplete = true;
                } else {
                    // Non-critical and no room — reject.
                    return Err("spool cap exceeded".to_string());
                }
                break;
            }
        }

        let entry = SpoolEntry {
            envelope,
            attempts: 0,
            next_retry_mono: 0,
            last_failure_mono: None,
            delivery_status: DeliveryStatus::Retryable,
        };
        self.entries.push(entry);
        self.total_bytes += entry_size;
        Ok(())
    }

    pub fn next_entry(&mut self, mono: u64) -> Option<SpoolEntry> {
        // Peek: return a clone of the first ready entry
        self.entries
            .iter()
            .find(|e| e.next_retry_mono <= mono)
            .cloned()
    }

    pub fn record_failure(&mut self, idx: usize, mono: u64, status: DeliveryStatus) {
        if idx < self.entries.len() {
            let entry = &mut self.entries[idx];
            entry.attempts += 1;
            entry.last_failure_mono = Some(mono);

            match status {
                DeliveryStatus::Misconfigured => {
                    // 4xx — misconfigured sink, no retry; mark and surface locally once.
                    entry.delivery_status = DeliveryStatus::Misconfigured;
                    entry.next_retry_mono = mono;
                }
                DeliveryStatus::Retryable => {
                    // 5xx/timeout — apply retry ladder per docs §8.
                    let ladder = &self.config.retry_ladder;
                    if entry.delivery_status == DeliveryStatus::Retryable
                        && entry.attempts as usize <= ladder.len()
                    {
                        let backoff = ladder[entry.attempts as usize - 1];
                        entry.next_retry_mono = mono.saturating_add(backoff);
                    } else if entry.delivery_status == DeliveryStatus::Retryable {
                        // 5 attempts exhausted — park the entry (visible, not hidden)
                        entry.delivery_status = DeliveryStatus::Misconfigured;
                    } else {
                        // Already misconfigured: no retry, stay parked
                        entry.next_retry_mono = mono;
                    }
                }
            }
        }
    }

    /// Mark a sink as misconfigured (4xx) with no retry (§8 reliability).
    /// Surfaces locally once; caller is responsible for the surface notification.
    pub fn mark_misconfigured(&mut self, idx: usize) {
        if idx < self.entries.len() {
            self.entries[idx].delivery_status = DeliveryStatus::Misconfigured;
        }
    }

    /// Check whether an entry is parked (exhausted retries or misconfigured).
    pub fn is_parked(&self, idx: usize) -> bool {
        idx < self.entries.len()
            && self.entries[idx].delivery_status == DeliveryStatus::Misconfigured
    }

    /// Number of remaining retry attempts for a retryable entry.
    pub fn remaining_retries(&self, idx: usize) -> usize {
        if idx >= self.entries.len() {
            return 0;
        }
        let entry = &self.entries[idx];
        if entry.delivery_status == DeliveryStatus::Misconfigured {
            return 0;
        }
        let ladder_len = self.config.retry_ladder.len();
        ladder_len.saturating_sub(entry.attempts as usize)
    }

    /// Index of the entry carrying `alert_id`, for recording its outcome.
    pub fn index_of(&self, alert_id: &str) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.envelope.alert_id == alert_id)
    }

    pub fn record_success(&mut self, idx: usize) {
        if idx < self.entries.len() {
            let entry_size = serde_json::to_string(&self.entries[idx].envelope)
                .map(|s| s.len() as u64)
                .unwrap_or(0);
            self.total_bytes = self.total_bytes.saturating_sub(entry_size);
            self.entries.remove(idx);
            // If delivery_incomplete was set and we've freed enough room,
            // clear the flag.
            if self.delivery_incomplete && self.total_bytes < self.config.max_total_bytes {
                self.delivery_incomplete = false;
            }
        }
    }

    /// Clear the `delivery_incomplete` flag when capacity is available.
    /// Call after enqueues or deliveries have freed space under the 32 MB cap.
    pub fn clear_delivery_incomplete(&mut self) {
        if self.delivery_incomplete && self.total_bytes < self.config.max_total_bytes {
            self.delivery_incomplete = false;
        }
    }

    pub fn check_dead_man_heartbeat(&self) -> bool {
        self.check_dead_man_heartbeat_at(get_mono())
    }

    /// The same question at a supplied `mono`, so a caller that already carries the run loop's
    /// elapsed time (and a test that injects it) does not mix clocks.
    pub fn check_dead_man_heartbeat_at(&self, now: u64) -> bool {
        // Due if never recorded (dead_man_last_heartbeat == 0), or once the interval has run.
        if self.dead_man_last_heartbeat == 0 {
            return true;
        }
        match self.config.dead_man_interval_mono {
            Some(interval) => now.saturating_sub(self.dead_man_last_heartbeat) >= interval,
            // A configured switch with no interval is due once only: the default is an hour.
            None => false,
        }
    }

    pub fn record_heartbeat(&mut self) {
        self.record_heartbeat_at(get_mono());
    }

    /// `.max(1)` so the sentinel 0 ("never recorded") is never stored.
    pub fn record_heartbeat_at(&mut self, now: u64) {
        self.dead_man_last_heartbeat = now.max(1);
    }
}

// ---------------------------------------------------------------------------
// DeliveryConfig
// ---------------------------------------------------------------------------

/// A `HH:MM-HH:MM` quiet window (§7). Windows may wrap past midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    start: u32,
    end: u32,
}

impl QuietHours {
    /// Parse the `docs/alerting.md` §10 form (`23:00-07:00`); `None` if malformed.
    pub fn parse(text: &str) -> Option<Self> {
        let (start, end) = text.split_once('-')?;
        Some(Self {
            start: clock_minutes(start)?,
            end: clock_minutes(end)?,
        })
    }

    /// True when `minute_of_day` falls inside the window.
    pub fn contains(&self, minute_of_day: u32) -> bool {
        let minute = minute_of_day % 1_440;
        if self.start <= self.end {
            minute >= self.start && minute < self.end
        } else {
            minute >= self.start || minute < self.end
        }
    }
}

fn clock_minutes(text: &str) -> Option<u32> {
    if text.len() != 5 || text.as_bytes()[2] != b':' {
        return None;
    }
    let hours = text[0..2].parse::<u32>().ok()?;
    let minutes = text[3..5].parse::<u32>().ok()?;
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

pub struct DeliveryConfig {
    pub cooldown_mono: u64,
    /// Digest window for low/medium batching; `None` means send immediately.
    pub digest_window_mono: Option<u64>,
    /// Quiet hours (§7); `None` means alerts page around the clock.
    pub quiet_hours: Option<QuietHours>,
}

impl DeliveryConfig {
    pub fn defaults() -> Self {
        Self {
            cooldown_mono: 10_000,
            digest_window_mono: Some(4 * 60 * 60 * 1000), // 4h in ms
            quiet_hours: None,
        }
    }
}

/// Parse a `docs/alerting.md` §10 duration (`30s`, `15m`, `4h`, `1d`) into
/// milliseconds. `None` for a malformed or zero-length duration.
pub fn duration_millis(text: &str) -> Option<u64> {
    let (digits, unit) = text.split_at_checked(text.len().checked_sub(1)?)?;
    let scale = match unit {
        "s" => 1_000,
        "m" => 60_000,
        "h" => 3_600_000,
        "d" => 86_400_000,
        _ => return None,
    };
    digits
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0)?
        .checked_mul(scale)
}

// ---------------------------------------------------------------------------
// DeliveryManager
// ---------------------------------------------------------------------------

/// One alert waiting for its digest window to close.
pub struct DigestEntry {
    /// `(rule_id, severity)` of the window this entry belongs to.
    pub key: (String, Severity),
    pub entry: SpoolEntry,
}

pub struct DeliveryManager {
    pub spool: BoundedSpool,
    pub config: DeliveryConfig,
    pub last_delivery_mono: std::collections::HashMap<String, u64>,
    /// When each `(rule_id, severity)` digest window opened.
    pub last_digest_mono: std::collections::HashMap<(String, Severity), u64>,
    /// Alerts held for the digest, each tagged with its window key.
    pub digest_entries: Vec<DigestEntry>,
}

impl DeliveryManager {
    pub fn new(spool: BoundedSpool, config: DeliveryConfig) -> Self {
        Self {
            spool,
            config,
            last_delivery_mono: std::collections::HashMap::new(),
            last_digest_mono: std::collections::HashMap::new(),
            digest_entries: Vec::new(),
        }
    }

    /// Move an entry out of the spool and into the digest buffer. Suppressed
    /// messages wait for the digest instead of disappearing (§7: silence is a
    /// deliberate choice, never an accident).
    fn hold(&mut self, idx: usize, entry: SpoolEntry, mono: u64) {
        let key = (entry.envelope.rule.id.clone(), entry.envelope.severity);
        self.last_digest_mono.entry(key.clone()).or_insert(mono);
        self.spool.record_success(idx);
        self.digest_entries.push(DigestEntry { key, entry });
    }

    /// Pick the next entry that is due for delivery.
    ///
    /// - Critical severity and D1/D2 alerts page immediately.
    /// - Quiet hours (§7) defer everything else when there is a digest window to
    ///   land in; only criticals are guaranteed to pass.
    /// - Low/medium are held for the digest window and released once it elapses;
    ///   `flush_digest` drains what was held.
    /// - `digest_window_mono == None` disables batching entirely.
    /// - Cooldown is keyed by rule (§8): an entry whose rule is cooling down is skipped, so it
    ///   never blocks another rule's alert sitting behind it in the spool.
    ///
    /// `minute_of_day` is the local wall clock (0 = midnight) used to evaluate
    /// quiet hours; `None` skips that check.
    pub fn try_deliver(&mut self, mono: u64, minute_of_day: Option<u32>) -> Option<SpoolEntry> {
        let idx = self.spool.entries.iter().position(|e| {
            e.next_retry_mono <= mono
                && e.delivery_status != DeliveryStatus::Misconfigured
                && !self.in_cooldown(&e.envelope.rule.id, mono)
        })?;
        let entry = self.spool.entries[idx].clone();
        let rule_id = entry.envelope.rule.id.clone();
        let severity = entry.envelope.severity;

        // Quiet hours: D1/D2 and criticals still page, everything else waits for
        // the digest. Without a digest window there is nowhere to hold them, so
        // page rather than drop.
        let always_pages = severity == Severity::Critical
            || entry.envelope.tier == "D1"
            || entry.envelope.tier == "D2";
        let quiet = self
            .config
            .quiet_hours
            .zip(minute_of_day)
            .is_some_and(|(window, minute)| window.contains(minute));
        if quiet && !always_pages && self.config.digest_window_mono.is_some() {
            self.hold(idx, entry, mono);
            return None;
        }

        // Digest batching: low/medium wait for a window to close. D1/D2 are
        // evidence-grade and always page, so they are never batched.
        let batchable = matches!(severity, Severity::Low | Severity::Medium) && !always_pages;
        if let (true, Some(window)) = (batchable, self.config.digest_window_mono) {
            let digest_key = (rule_id.clone(), severity);
            let hold = self
                .last_digest_mono
                .get(&digest_key)
                .is_none_or(|&last| mono.saturating_sub(last) < window);
            if hold {
                self.hold(idx, entry, mono);
                return None;
            }
            // Window elapsed: this entry goes out and starts the next window.
            self.last_digest_mono.insert(digest_key, mono);
        }

        self.last_delivery_mono.insert(rule_id, mono);
        Some(entry)
    }

    /// Whether `rule_id` is still inside its cooldown window.
    ///
    /// The key is the rule (§8), so a rule that just alerted silences only itself; D1 and
    /// AI-REL* rules are exempt.
    fn in_cooldown(&self, rule_id: &str, mono: u64) -> bool {
        if rule_id.starts_with("AI-REL") || rule_id.starts_with("D1") {
            return false;
        }
        self.last_delivery_mono
            .get(rule_id)
            .is_some_and(|&last| mono.saturating_sub(last) < self.config.cooldown_mono)
    }

    /// Drain the digest buffer once its window has elapsed.
    pub fn flush_digest(&mut self, mono: u64) -> Vec<SpoolEntry> {
        let Some(window) = self.config.digest_window_mono else {
            // Batching disabled: nothing is ever held.
            return Vec::new();
        };

        // Each (rule, severity) window opens when its first entry is held, so they
        // expire independently: only the windows that have elapsed release their
        // entries, and the rest keep waiting.
        let windows = &self.last_digest_mono;
        let mut ready = Vec::new();
        self.digest_entries.retain(|held| {
            let due = windows
                .get(&held.key)
                .is_some_and(|last| mono.saturating_sub(*last) >= window);
            if due {
                ready.push(held.entry.clone());
            }
            !due
        });
        if ready.is_empty() {
            return ready;
        }
        self.last_digest_mono
            .retain(|_, last| mono.saturating_sub(*last) < window);
        ready
    }
}

// ---------------------------------------------------------------------------
// Delivery loop
// ---------------------------------------------------------------------------

/// Where a delivered alert finally goes (a file sink, a webhook, …).
pub trait AlertSink {
    /// Send one alert. `Err` says whether a retry could help (§8).
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus>;

    /// §8.1: the once-a-day housekeeping a sink owns. Only the audit file has any; anything
    /// remote has nothing to age, so the default does nothing.
    fn sweep(&mut self, _now_unix: i64) {}
}

/// §8: a sink gets 8 s before the attempt counts as a timeout.
const SINK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// POST a rendered body. 2xx is delivered; 4xx is a bad configuration (no retry); everything
/// else (5xx, timeout, transport) is worth the retry ladder.
fn post(url: &str, body: &str, headers: &[(String, String)]) -> Result<(), DeliveryStatus> {
    let client = reqwest::blocking::Client::builder()
        .timeout(SINK_TIMEOUT)
        .build()
        .map_err(|_| DeliveryStatus::Retryable)?;
    let mut request = client
        .post(url)
        .header("content-type", "application/json")
        .body(body.to_string());
    for (name, value) in headers {
        request = request.header(name, value);
    }
    match request.send() {
        Ok(response) if response.status().is_success() => Ok(()),
        Ok(response) if response.status().is_client_error() => Err(DeliveryStatus::Misconfigured),
        Ok(_) => Err(DeliveryStatus::Retryable),
        Err(_) => Err(DeliveryStatus::Retryable),
    }
}

/// §8's dead-man switch: the one POST an hour to the user's own URL, so a monitor that stops
/// receiving them knows this daemon died.
///
/// The body says only that the daemon is alive — no host, no alert, no account path — and §9
/// signs it like a webhook when the user set a secret, so a receiver can tell an AgentHound ping
/// from any other request. `2xx` is sent; `4xx` is a URL that needs a person, and everything else
/// is worth asking again at the next interval.
pub fn send_heartbeat(url: &str, secret: Option<&str>) -> Result<(), DeliveryStatus> {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs().to_string())
        .unwrap_or_default();
    let body = format!("{{\"schema\":\"agenthound.heartbeat/v1\",\"ts\":{timestamp}}}");
    let headers = match secret {
        Some(secret) => hmac_headers(secret, &timestamp, &body),
        None => Vec::new(),
    };
    post(url, &body, &headers)
}

impl AlertSink for WebhookSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        let body = self.render(envelope);
        let headers = match &self.secret {
            Some(secret) => {
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|elapsed| elapsed.as_secs().to_string())
                    .unwrap_or_default();
                hmac_headers(secret, &timestamp, &body)
            }
            None => Vec::new(),
        };
        post(&self.url, &body, &headers)
    }
}

impl AlertSink for SlackSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        post(&self.webhook, &self.render(envelope), &[])
    }
}

impl AlertSink for TelegramSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        let url = format!("https://api.telegram.org/bot{}/sendMessage", self.token);
        let body = serde_json::json!({
            "chat_id": self.chat_id,
            "text": self.render(envelope),
            "parse_mode": "MarkdownV2",
        })
        .to_string();
        post(&url, &body, &[])
    }
}

/// Every configured sink, delivered to in turn (§8: "backoff is per sink" starts here: one
/// failure does not skip the sinks after it).
///
/// Each sink may carry its own privacy level (§6). The level lives beside the sink rather than in
/// it, because the rendering is the envelope's: a sink with a level of its own receives the
/// envelope with that level, and one without receives it as the caller built it.
#[derive(Default)]
pub struct SinkSet {
    sinks: Vec<(Option<PrivacyLevel>, Box<dyn AlertSink>)>,
}

impl SinkSet {
    pub fn new(sinks: Vec<Box<dyn AlertSink>>) -> Self {
        Self {
            sinks: sinks.into_iter().map(|sink| (None, sink)).collect(),
        }
    }

    /// §6: the sinks that chose their own level, in delivery order.
    pub fn with_privacy(sinks: Vec<(Option<PrivacyLevel>, Box<dyn AlertSink>)>) -> Self {
        Self { sinks }
    }

    pub fn len(&self) -> usize {
        self.sinks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sinks.is_empty()
    }

    /// §8.1: hand the daily housekeeping to every sink that has some.
    pub fn sweep(&mut self, now_unix: i64) {
        for (_, sink) in &mut self.sinks {
            sink.sweep(now_unix);
        }
    }
}

impl AlertSink for SinkSet {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        let mut status: Option<DeliveryStatus> = None;
        for (privacy, sink) in &mut self.sinks {
            // §6: the sink's own level wins over the envelope's; without one the envelope is sent
            // as the caller built it (the daemon put `alerts.default_privacy` there).
            let own_level;
            let envelope = match privacy {
                Some(level) if *level != envelope.privacy => {
                    own_level = AlertEnvelope {
                        privacy: *level,
                        ..envelope.clone()
                    };
                    &own_level
                }
                _ => envelope,
            };
            if let Err(failure) = sink.deliver(envelope) {
                // A misconfigured sink is the more useful report: it needs a person, not a retry.
                status = Some(match (status, failure) {
                    (Some(DeliveryStatus::Misconfigured), _)
                    | (_, DeliveryStatus::Misconfigured) => DeliveryStatus::Misconfigured,
                    _ => DeliveryStatus::Retryable,
                });
            }
        }
        status.map_or(Ok(()), Err)
    }
}

/// What one `DeliveryLoop::tick` did, for status and tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TickReport {
    pub delivered: usize,
    pub failed: usize,
}

/// The production driver: pulls entries out of the spool, hands them to a sink,
/// and flushes digest windows as they close.
pub struct DeliveryLoop<S: AlertSink> {
    pub manager: DeliveryManager,
    pub sink: S,
}

impl<S: AlertSink> DeliveryLoop<S> {
    pub fn new(manager: DeliveryManager, sink: S) -> Self {
        Self { manager, sink }
    }

    /// Deliver what is due, then flush any digest window that has closed.
    ///
    /// `minute_of_day` is the local wall clock for quiet hours; `None` skips it.
    pub fn tick(&mut self, mono: u64, minute_of_day: Option<u32>) -> TickReport {
        let mut report = TickReport::default();

        while let Some(entry) = self.manager.try_deliver(mono, minute_of_day) {
            let idx = self.manager.spool.index_of(&entry.envelope.alert_id);
            match self.sink.deliver(&entry.envelope) {
                Ok(()) => {
                    report.delivered += 1;
                    if let Some(idx) = idx {
                        self.manager.spool.record_success(idx);
                    }
                }
                Err(status) => {
                    report.failed += 1;
                    if let Some(idx) = idx {
                        self.manager.spool.record_failure(idx, mono, status);
                    }
                }
            }
        }

        // Digest entries have already left the spool, so a failure re-enqueues
        // them; they retry on the next tick like any other entry.
        for entry in self.manager.flush_digest(mono) {
            if self.sink.deliver(&entry.envelope).is_ok() {
                report.delivered += 1;
            } else {
                report.failed += 1;
                if let Err(error) = self.manager.spool.enqueue(entry.envelope) {
                    eprintln!("agenthound: undelivered digest alert dropped: {error}");
                }
            }
        }

        report
    }
}

// ---------------------------------------------------------------------------
// get_mono helper
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn make_envelope(severity: Severity, alert_id: &str) -> AlertEnvelope {
        AlertEnvelope {
            schema: ENVELOPE_SCHEMA.to_string(),
            alert_id: alert_id.to_string(),
            incident_id: "inc-test".to_string(),
            created_at: "2026-12-02T00:00:00Z".to_string(),
            severity,
            score: 100,
            tier: "D1".to_string(),
            confidence: Confidence::Certain,
            rule: RuleRef {
                id: "AI-CAN-001".to_string(),
                version: 1,
            },
            title: "Test alert".to_string(),
            agent: AgentInfo {
                family: "claude-code".to_string(),
                version: "2.1.4".to_string(),
                install: "user".to_string(),
                binary_hash: "sha256:9ab1...".to_string(),
            },
            subject: SubjectInfo {
                kind: "endpoint".to_string(),
                value: "api.example.com".to_string(),
                first_seen: "2026-12-02T00:00:00Z".to_string(),
                allowlisted: false,
            },
            evidence: vec!["ev_1".to_string()],
            actions: vec!["rotate_key".to_string()],
            privacy: PrivacyLevel::Verbose,
            machine: MachineInfo {
                host: "test-host".to_string(),
                os: "linux".to_string(),
                ah_version: "0.1.3".to_string(),
            },
        }
    }

    fn make_config(max_total_bytes: u64) -> SpoolConfig {
        SpoolConfig {
            max_total_bytes,
            retry_ladder: vec![1_000],
            dead_man_interval_mono: None,
            dead_man_url: None,
            dead_man_secret: None,
        }
    }

    #[test]
    fn envelope_schema() {
        assert_eq!(ENVELOPE_SCHEMA, "agenthound.alert/v1");
    }

    #[test]
    fn enqueue_under_cap() {
        let mut spool = BoundedSpool::new(make_config(10_000));
        let env = make_envelope(Severity::Low, "low-001");
        assert!(spool.enqueue(env).is_ok());
        assert_eq!(spool.entries.len(), 1);
        assert!(!spool.delivery_incomplete);
    }

    #[test]
    fn enqueue_over_cap_drops_oldest_low_medium() {
        let mut spool = BoundedSpool::new(make_config(200));
        // Enqueue a low entry
        let low = make_envelope(Severity::Low, "low-001");
        spool.enqueue(low).expect("first low");
        // Enqueue a medium entry
        let med = make_envelope(Severity::Medium, "med-001");
        spool.enqueue(med).expect("medium");
        // Enqueue a critical — should drop oldest low/medium to make room
        let crit = make_envelope(Severity::Critical, "crit-001");
        assert!(spool.enqueue(crit).is_ok(), "critical should be enqueued");
        // Critical should be present
        assert!(
            spool
                .entries
                .iter()
                .any(|e| e.envelope.severity == Severity::Critical)
        );
    }

    #[test]
    fn critical_preservation() {
        let mut spool = BoundedSpool::new(make_config(100));
        // Enqueue two criticals — both should be retained
        let c1 = make_envelope(Severity::Critical, "crit-001");
        let c2 = make_envelope(Severity::Critical, "crit-002");
        assert!(spool.enqueue(c1).is_ok());
        assert!(spool.enqueue(c2).is_ok());
        let crit_count = spool
            .entries
            .iter()
            .filter(|e| e.envelope.severity == Severity::Critical)
            .count();
        assert_eq!(crit_count, 2, "both criticals should be retained");
        assert!(
            spool.delivery_incomplete,
            "delivery_incomplete should be set"
        );
    }

    fn manager_with_digest(severity: Severity, digest_window_mono: Option<u64>) -> DeliveryManager {
        let spool = BoundedSpool::new(make_config(10_000));
        let mut delivery = DeliveryManager::new(
            spool,
            DeliveryConfig {
                cooldown_mono: 0,
                digest_window_mono,
                quiet_hours: None,
            },
        );
        let mut envelope = make_envelope(severity, "env-001");
        envelope.tier = "D3".to_string();
        delivery.spool.enqueue(envelope).expect("enqueue");
        delivery
    }

    #[test]
    fn critical_and_high_deliver_immediately() {
        for severity in [Severity::Critical, Severity::High] {
            let mut delivery = manager_with_digest(severity, Some(4 * 60 * 60 * 1000));
            assert!(
                delivery.try_deliver(0, None).is_some(),
                "{severity:?} should bypass the digest window"
            );
            assert!(delivery.digest_entries.is_empty());
        }
    }

    #[test]
    fn low_medium_are_held_inside_digest_window() {
        for severity in [Severity::Low, Severity::Medium] {
            let mut delivery = manager_with_digest(severity, Some(4 * 60 * 60 * 1000));
            assert!(
                delivery.try_deliver(0, None).is_none(),
                "{severity:?} should be held for the digest"
            );
            assert_eq!(delivery.digest_entries.len(), 1);
        }
    }

    #[test]
    fn flush_digest_releases_only_after_window_elapses() {
        let window = 4 * 60 * 60 * 1000;
        let mut delivery = manager_with_digest(Severity::Low, Some(window));
        delivery.try_deliver(0, None);
        // Same (rule, severity) key, so both entries share one window.
        let mut second = make_envelope(Severity::Low, "env-002");
        second.tier = "D3".to_string();
        delivery.spool.enqueue(second).unwrap();
        delivery.try_deliver(1_000, None);

        assert!(delivery.flush_digest(1_000).is_empty(), "window still open");
        let batch = delivery.flush_digest(window);
        assert_eq!(batch.len(), 2, "both held alerts flush together");
        assert!(delivery.digest_entries.is_empty(), "buffer drained");
    }

    fn config(digest: Option<&str>, quiet_hours: Option<&str>) -> DeliveryConfig {
        DeliveryConfig {
            digest_window_mono: digest.and_then(duration_millis),
            quiet_hours: quiet_hours.and_then(QuietHours::parse),
            ..DeliveryConfig::defaults()
        }
    }

    fn manager_with_quiet_hours(severity: Severity, tier: &str) -> DeliveryManager {
        let mut delivery = DeliveryManager::new(
            BoundedSpool::new(make_config(10_000)),
            config(Some("4h"), Some("23:00-07:00")),
        );
        let mut envelope = make_envelope(severity, "env-quiet");
        envelope.tier = tier.to_string();
        delivery.spool.enqueue(envelope).unwrap();
        delivery
    }

    fn minute(hour: u32, minute: u32) -> Option<u32> {
        Some(hour * 60 + minute)
    }

    #[test]
    fn quiet_hours_parse_wraps_midnight() {
        let window = QuietHours::parse("23:00-07:00").expect("valid window");
        assert!(window.contains(23 * 60 + 30), "inside, before midnight");
        assert!(window.contains(2 * 60), "inside, after midnight");
        assert!(window.contains(6 * 60 + 59), "last quiet minute");
        assert!(!window.contains(7 * 60), "window ends at 07:00");
        assert!(!window.contains(12 * 60), "midday is outside");
        assert!(window.contains(23 * 60), "window starts at 23:00");

        assert!(QuietHours::parse("25:00-07:00").is_none());
        assert!(QuietHours::parse("23:00").is_none());
    }

    #[test]
    fn quiet_hours_defer_low_to_digest() {
        let mut delivery = manager_with_quiet_hours(Severity::Low, "D3");
        assert!(
            delivery.try_deliver(0, minute(23, 30)).is_none(),
            "D3 low should wait for the digest during quiet hours"
        );
        assert_eq!(delivery.digest_entries.len(), 1, "held, not dropped");
        assert_eq!(
            delivery.flush_digest(4 * 60 * 60 * 1000).len(),
            1,
            "suppressed alert still reaches the digest"
        );
    }

    #[test]
    fn quiet_hours_still_page_d1_d2_and_critical() {
        for (severity, tier) in [
            (Severity::Low, "D1"),
            (Severity::Medium, "D2"),
            (Severity::Critical, "D3"),
        ] {
            let mut delivery = manager_with_quiet_hours(severity, tier);
            assert!(
                delivery.try_deliver(0, minute(23, 30)).is_some(),
                "{severity:?} {tier} must page during quiet hours"
            );
        }
    }

    #[test]
    fn quiet_hours_do_not_apply_outside_the_window() {
        let mut delivery = manager_with_quiet_hours(Severity::Critical, "D3");
        assert!(delivery.try_deliver(0, minute(12, 0)).is_some());
    }

    #[test]
    fn digest_window_comes_from_settings_duration() {
        assert_eq!(duration_millis("4h"), Some(4 * 60 * 60 * 1000));
        assert_eq!(duration_millis("15m"), Some(15 * 60 * 1000));
        assert_eq!(duration_millis("1d"), Some(86_400_000));
        assert_eq!(duration_millis("0s"), None);
        assert_eq!(duration_millis("4 hours"), None);

        assert_eq!(
            config(Some("4h"), None).digest_window_mono,
            Some(4 * 60 * 60 * 1000)
        );
        assert_eq!(config(None, None).digest_window_mono, None);
    }

    struct TestSink {
        outcome: Result<(), DeliveryStatus>,
        seen: Vec<String>,
    }

    impl TestSink {
        fn ok() -> Self {
            Self {
                outcome: Ok(()),
                seen: Vec::new(),
            }
        }
        fn failing(status: DeliveryStatus) -> Self {
            Self {
                outcome: Err(status),
                seen: Vec::new(),
            }
        }
    }

    impl AlertSink for TestSink {
        fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
            self.seen.push(envelope.alert_id.clone());
            self.outcome
        }
    }

    fn loop_with(severity: Severity, tier: &str, sink: TestSink) -> DeliveryLoop<TestSink> {
        let manager = manager_with_digest(severity, Some(4 * 60 * 60 * 1000));
        let mut manager = manager;
        // manager_with_digest always lands in the spool; retag the entry's tier.
        for entry in &mut manager.spool.entries {
            entry.envelope.tier = tier.to_string();
        }
        DeliveryLoop::new(manager, sink)
    }

    #[test]
    fn loop_delivers_critical_immediately() {
        let mut delivery = loop_with(Severity::Critical, "D3", TestSink::ok());
        let report = delivery.tick(0, None);
        assert_eq!(
            report,
            TickReport {
                delivered: 1,
                failed: 0
            }
        );
        assert!(delivery.manager.spool.entries.is_empty());
        assert_eq!(delivery.sink.seen, vec!["env-001".to_string()]);
    }

    #[test]
    fn loop_flushes_digest_when_the_window_closes() {
        let window = 4 * 60 * 60 * 1000;
        let mut delivery = loop_with(Severity::Low, "D3", TestSink::ok());

        assert_eq!(
            delivery.tick(0, None),
            TickReport {
                delivered: 0,
                failed: 0
            }
        );
        assert_eq!(delivery.manager.digest_entries.len(), 1);

        let report = delivery.tick(window, None);
        assert_eq!(
            report,
            TickReport {
                delivered: 1,
                failed: 0
            }
        );
        assert!(delivery.manager.digest_entries.is_empty());
    }

    #[test]
    fn loop_retries_a_transient_failure() {
        let mut delivery = loop_with(
            Severity::Critical,
            "D3",
            TestSink::failing(DeliveryStatus::Retryable),
        );
        let report = delivery.tick(0, None);
        assert_eq!(
            report,
            TickReport {
                delivered: 0,
                failed: 1
            }
        );
        assert_eq!(
            delivery.manager.spool.entries[0].attempts, 1,
            "ladder started"
        );

        // Past the first backoff step the entry is due again and succeeds.
        delivery.sink.outcome = Ok(());
        let report = delivery.tick(1_001, None);
        assert_eq!(
            report,
            TickReport {
                delivered: 1,
                failed: 0
            }
        );
        assert!(delivery.manager.spool.entries.is_empty());
    }

    #[test]
    fn loop_parks_a_misconfigured_sink_and_stops() {
        let mut delivery = loop_with(
            Severity::Critical,
            "D3",
            TestSink::failing(DeliveryStatus::Misconfigured),
        );
        let report = delivery.tick(0, None);
        assert_eq!(
            report,
            TickReport {
                delivered: 0,
                failed: 1
            }
        );

        // Parked entries are never retried, so the loop terminates instead of
        // spinning on the same 4xx forever.
        delivery.sink.outcome = Ok(());
        assert_eq!(
            delivery.tick(1_000, None),
            TickReport {
                delivered: 0,
                failed: 0
            }
        );
    }

    #[test]
    fn digest_windows_expire_independently() {
        let window = 4 * 60 * 60 * 1000;
        let mut delivery = DeliveryManager::new(
            BoundedSpool::new(make_config(100_000)),
            config(Some("4h"), None),
        );

        let mut first = make_envelope(Severity::Low, "env-a");
        first.rule.id = "AI-CAN-001".to_string();
        first.tier = "D3".to_string();
        delivery.spool.enqueue(first).unwrap();
        delivery.try_deliver(0, None);

        // A second rule opens its window half an hour later.
        let mut second = make_envelope(Severity::Low, "env-b");
        second.rule.id = "AI-CAN-002".to_string();
        second.tier = "D3".to_string();
        delivery.spool.enqueue(second).unwrap();
        delivery.try_deliver(30 * 60 * 1000, None);
        assert_eq!(delivery.digest_entries.len(), 2);

        // The first window closes; the second is still 30 minutes short.
        let released = delivery.flush_digest(window);
        assert_eq!(released.len(), 1, "only the elapsed rule releases");
        assert_eq!(released[0].envelope.rule.id, "AI-CAN-001");
        assert_eq!(
            delivery.digest_entries.len(),
            1,
            "the other rule keeps waiting"
        );
        assert!(
            delivery
                .last_digest_mono
                .contains_key(&("AI-CAN-002".to_string(), Severity::Low)),
            "the open window must still be tracked"
        );

        // Half an hour later the second window closes too.
        let released = delivery.flush_digest(window + 30 * 60 * 1000);
        assert_eq!(released.len(), 1);
        assert_eq!(released[0].envelope.rule.id, "AI-CAN-002");
        assert!(delivery.digest_entries.is_empty());
        assert!(delivery.last_digest_mono.is_empty());
    }

    #[test]
    fn configured_digest_window_drives_the_manager() {
        // `alerts.digest = "1h"` must batch for one hour, not the 4h default.
        let mut delivery = DeliveryManager::new(
            BoundedSpool::new(make_config(10_000)),
            config(Some("1h"), None),
        );
        let mut envelope = make_envelope(Severity::Low, "env-1h");
        envelope.tier = "D3".to_string();
        delivery.spool.enqueue(envelope).unwrap();

        assert!(
            delivery.try_deliver(0, None).is_none(),
            "held for the digest"
        );
        assert!(
            delivery.flush_digest(59 * 60 * 1000).is_empty(),
            "still inside the configured hour"
        );
        assert_eq!(
            delivery.flush_digest(60 * 60 * 1000).len(),
            1,
            "released once the configured hour elapsed"
        );
    }

    #[test]
    fn settings_digest_none_delivers_low_immediately() {
        let mut delivery =
            DeliveryManager::new(BoundedSpool::new(make_config(10_000)), config(None, None));
        delivery
            .spool
            .enqueue(make_envelope(Severity::Low, "env-001"))
            .unwrap();
        assert!(delivery.try_deliver(0, None).is_some());
    }

    #[test]
    fn digest_disabled_delivers_low_immediately() {
        let mut delivery = manager_with_digest(Severity::Low, None);
        assert!(delivery.try_deliver(0, None).is_some());
        assert!(delivery.digest_entries.is_empty());
    }

    #[test]
    fn total_bytes_accuracy_after_record_success() {
        let mut spool = BoundedSpool::new(make_config(10_000));
        let env = make_envelope(Severity::Low, "low-001");
        let expected_size = serde_json::to_string(&env)
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        spool.enqueue(env).expect("enqueue");
        assert_eq!(spool.total_bytes, expected_size);

        // Record success on idx 0
        spool.record_success(0);
        assert_eq!(
            spool.total_bytes, 0,
            "total_bytes should be 0 after removal"
        );
        assert!(spool.entries.is_empty());
    }

    /// T-152: §4 spells the envelope's enums in lower case.
    #[test]
    fn envelope_lowercase_matches_the_spec() {
        let envelope = make_envelope(Severity::Critical, "crit-001");
        let json = serde_json::to_string(&envelope).expect("the envelope is JSON");
        assert!(
            json.contains("\"severity\":\"critical\""),
            "severity is lower case: {json}"
        );
        assert!(
            json.contains("\"confidence\":\"certain\""),
            "confidence is lower case: {json}"
        );
        assert!(
            json.contains("\"privacy\":\"verbose\""),
            "privacy is lower case: {json}"
        );
    }

    /// T-195: §8's dead-man switch is due at once and then once an interval has run, measured on
    /// the clock the caller injects — the run loop's own elapsed time, not a second origin.
    #[test]
    fn heartbeat_due_follows_the_injected_clock() {
        let mut spool = BoundedSpool::new(SpoolConfig {
            max_total_bytes: 1024,
            retry_ladder: vec![1_000],
            dead_man_interval_mono: Some(3_600_000),
            dead_man_url: Some("http://127.0.0.1:9/hook".to_string()),
            dead_man_secret: None,
        });
        assert!(
            spool.check_dead_man_heartbeat_at(0),
            "an install that has never pinged is due at once"
        );
        spool.record_heartbeat_at(1_000);
        assert!(
            !spool.check_dead_man_heartbeat_at(1_000),
            "the tick that sent it is not due again"
        );
        assert!(
            !spool.check_dead_man_heartbeat_at(1_000 + 3_599_999),
            "one millisecond short of the hour is not due"
        );
        assert!(
            spool.check_dead_man_heartbeat_at(1_000 + 3_600_000),
            "an hour later the switch beats again"
        );
    }

    /// Negative: no sink render carries a capitalised variant, only the spec's spelling (Slack
    /// and Telegram upper-case the severity word for display, so upper case is allowed).
    #[test]
    fn envelope_lowercase_no_sink_render_capitalises() {
        let envelope = make_envelope(Severity::Critical, "crit-001");
        let dir = std::env::temp_dir().join(format!(
            "agenthound-alert-lowercase-{}-{}",
            std::process::id(),
            get_mono()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("alerts.jsonl");
        let mut file = FileSink::new(&path).expect("file sink");
        file.write_alert(&envelope).expect("file sink write");
        let file_render = std::fs::read_to_string(&path).expect("read back");
        let _ = std::fs::remove_dir_all(&dir);

        let renders = [
            ("file", file_render),
            (
                "webhook",
                WebhookSink::new("https://example.com/webhook").render(&envelope),
            ),
            (
                "slack",
                SlackSink::new("https://hooks.slack.com/test").render(&envelope),
            ),
            (
                "telegram",
                TelegramSink::new("bot_token", "chat_id").render(&envelope),
            ),
        ];
        let capitalised = [
            "Critical", "High", "Medium", "Low", "Possible", "Likely", "Certain", "Minimal",
            "Standard", "Verbose",
        ];
        for (name, render) in &renders {
            for variant in capitalised {
                assert!(
                    !render.contains(variant),
                    "{name} render carries the capitalised variant {variant}: {render}"
                );
            }
        }
    }

    /// T-153: §6 keeps a path on this machine at `minimal`; a remote sink gets its class.
    #[test]
    fn privacy_minimal_replaces_path_subjects_with_their_class() {
        for (path, class) in [
            ("/home/fakeuser/.codex/config.toml", "config"),
            ("/home/fakeuser/.ssh/id_rsa", "secret-scope"),
        ] {
            let mut envelope = make_envelope(Severity::High, "priv-001");
            envelope.privacy = PrivacyLevel::Minimal;
            envelope.agent.install = "/home/fakeuser/.local/bin/claude".to_string();
            envelope.subject.kind = "path".to_string();
            envelope.subject.value = path.to_string();

            let renders = [
                (
                    "webhook",
                    WebhookSink::new("https://example.com/webhook").render(&envelope),
                ),
                (
                    "slack",
                    SlackSink::new("https://hooks.slack.com/test").render(&envelope),
                ),
                (
                    "telegram",
                    TelegramSink::new("bot_token", "chat_id").render(&envelope),
                ),
            ];
            for (name, render) in renders {
                assert!(
                    render.contains(class),
                    "{name} should name the class {class}: {render}"
                );
                assert!(
                    !render.contains("fakeuser"),
                    "{name} leaks the user name at minimal: {render}"
                );
            }
        }
    }

    /// Negative: at `standard` the daemon's folded path is what travels.
    #[test]
    fn privacy_minimal_standard_keeps_the_folded_path() {
        let mut envelope = make_envelope(Severity::High, "priv-002");
        envelope.privacy = PrivacyLevel::Standard;
        envelope.subject.kind = "path".to_string();
        envelope.subject.value = "~/.codex/config.toml".to_string();

        let renders = [
            (
                "webhook",
                WebhookSink::new("https://example.com/webhook").render(&envelope),
            ),
            (
                "slack",
                SlackSink::new("https://hooks.slack.com/test").render(&envelope),
            ),
            (
                "telegram",
                TelegramSink::new("bot_token", "chat_id").render(&envelope),
            ),
        ];
        for (name, render) in renders {
            assert!(
                render.contains("~/.codex/config.toml"),
                "{name} should keep the folded path at standard: {render}"
            );
        }
    }
}
