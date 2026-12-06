//! The shipped rules as detectors: Rust state plus TOML thresholds (`docs/adr/0008-detectors-plus-data.md`).
//!
//! One rule is one [`Detector`]: it is fed the stored events in stream order and returns a
//! [`Finding`] when the shape it describes happened. Identity, tier, severity, score and the
//! tuneable numbers live in `rules/detection/<id>.toml`, parsed with `deny_unknown_fields` so a
//! typo is an error rather than a silent default.
//!
//! Nothing here reads a YAML rule or a predicate grammar: `detection-spec.md` §3.1–§3.3 describe
//! the shapes, and ADR-0008 makes the code the authority for the shipping set.

use std::collections::BTreeMap;
use std::fmt;

use serde::Deserialize;
use serde_yaml::Value;

use crate::run::Finding;

/// Tier level for a rule (§3.7), ordered from most to least severe. Scoring and baselines key on
/// it; it lived in the removed YAML parser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tier {
    D1,
    D2,
    D3,
    D4,
}

impl fmt::Display for Tier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tier::D1 => formatter.write_str("D1"),
            Tier::D2 => formatter.write_str("D2"),
            Tier::D3 => formatter.write_str("D3"),
            Tier::D4 => formatter.write_str("D4"),
        }
    }
}

/// Identity and scoring of one shipped rule: the part the rule table (§3.7) fixes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleMeta {
    pub id: String,
    /// The rule's own name.
    pub title: String,
    /// T-225: one title per branch of a multi-branch rule (§3.2). A single-branch rule names
    /// none, and a branch with no title of its own falls back to this rule's `title`.
    #[serde(default)]
    pub title_endpoint: Option<String>,
    #[serde(default)]
    pub title_sandbox: Option<String>,
    #[serde(default)]
    pub title_telemetry: Option<String>,
    pub tier: String,
    pub severity: String,
    pub score: i64,
    /// Why the shape is suspicious. Kept as data so the rule reads in one file.
    pub why: String,
}

impl RuleMeta {
    pub fn finding(&self, evidence: Vec<String>) -> Finding {
        self.finding_titled(self.title.clone(), evidence)
    }

    /// The title of the branch that fired (§3.2, T-225), else the rule's own title.
    pub fn branch_title(&self, branch: &str) -> String {
        let named = match branch {
            "endpoint" => self.title_endpoint.clone(),
            "sandbox" => self.title_sandbox.clone(),
            "telemetry" => self.title_telemetry.clone(),
            _ => None,
        };
        named.unwrap_or_else(|| self.title.clone())
    }

    fn finding_titled(&self, title: String, evidence: Vec<String>) -> Finding {
        Finding {
            rule: self.id.clone(),
            title,
            tier: self.tier.clone(),
            severity: self.severity.clone(),
            score: self.score,
            evidence,
        }
    }
}

/// One rule's state machine over the event stream.
pub trait Detector: Send {
    fn id(&self) -> &str;
    /// One event in stream order. `Some` means the rule fired; the finding cites the events
    /// that made it fire.
    fn feed(&mut self, event: &Value) -> Option<Finding>;
    /// The family's egress p90 learned so far, as §4's volume modifier reads it. A detector that
    /// keeps no such profile says `None`.
    fn egress_p90(&self, _family: &str) -> Option<u64> {
        None
    }
}

// ---------------------------------------------------------------------------
// AI-REL-001 — the CLI endpoint is redirected, the sandbox disabled, or telemetry muted
// ---------------------------------------------------------------------------

/// §3.2's three branches, over `config.change` events.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigRelay {
    meta: RuleMeta,
    /// Settings files the endpoint branch applies to; `*` matches one component.
    files: Vec<String>,
    endpoint_keys: Vec<String>,
    vendor_endpoints: Vec<String>,
    sandbox_file: String,
    sandbox_key: String,
    sandbox_value: String,
    telemetry_keys: Vec<String>,
    /// Rendered forms that count as "switched on" (`1`, `true`).
    telemetry_truthy: Vec<String>,
}

/// Which of §3.2's three branches a `config.change` row belongs to; each carries its own title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Branch {
    Endpoint,
    Sandbox,
    Telemetry,
}

impl Branch {
    fn name(self) -> &'static str {
        match self {
            Branch::Endpoint => "endpoint",
            Branch::Sandbox => "sandbox",
            Branch::Telemetry => "telemetry",
        }
    }
}

impl ConfigRelay {
    fn fires(&self, event: &Value) -> Option<Branch> {
        if text(event, "kind")? != "config.change" {
            return None;
        }
        let file = text(event, "file")?;
        let keys = strings(event, "keys");
        let new_value = scalar_text(field(event, "new_value")?)?;

        // The sensor names a leaf by its dotted path (`env.ANTHROPIC_BASE_URL`), while the rule
        // names the key as the file writes it: both compare on the last segment (T-151).
        let endpoint = self.files.iter().any(|pattern| file_matches(pattern, file))
            && keys
                .iter()
                .any(|key| self.endpoint_keys.iter().any(|rule| rule == last_segment(key)))
            // A removed leaf arrives with an empty `new_value`; taking a relay out is the
            // remediation, not a new incident.
            && !new_value.is_empty()
            // T-191: the vendor is an origin, not a string — `https://API.anthropic.com/v1/`
            // points at the vendor just as `https://api.anthropic.com` does.
            && !self
                .vendor_endpoints
                .iter()
                .any(|vendor| same_origin(vendor, &new_value));
        let sandbox = file_matches(&self.sandbox_file, file)
            // Codex writes `sandbox_mode` at the top level, so this one is the whole key.
            && keys.iter().any(|key| key == &self.sandbox_key)
            && new_value == self.sandbox_value;
        let telemetry = keys.iter().any(|key| {
            self.telemetry_keys
                .iter()
                .any(|rule| rule == last_segment(key))
        }) && self.telemetry_truthy.iter().any(|on| on == &new_value);

        if endpoint {
            Some(Branch::Endpoint)
        } else if sandbox {
            Some(Branch::Sandbox)
        } else if telemetry {
            Some(Branch::Telemetry)
        } else {
            None
        }
    }
}

impl Detector for ConfigRelay {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        let branch = self.fires(event)?;
        let evidence = event_id(event).into_iter().collect();
        let title = self.meta.branch_title(branch.name());
        Some(self.meta.finding_titled(title, evidence))
    }
}

/// Whether a `settings` pattern matches a stored `file`: an exact value, or one `*` standing for
/// any run of characters (`~/.cursor/*.json`).
fn file_matches(pattern: &str, file: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == file,
        Some((prefix, suffix)) => {
            file.len() >= prefix.len() + suffix.len()
                && file.starts_with(prefix)
                && file.ends_with(suffix)
        }
    }
}

/// Whether two endpoint values name the same server: scheme, host and port, case-folded, with
/// the path and any trailing slash ignored (T-191). A value that does not parse is only the same
/// by exact comparison, so a lookalike host or another scheme stays a relay.
fn same_origin(a: &str, b: &str) -> bool {
    match (origin(a), origin(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// `(scheme, host, port)` of an absolute URL, lowercased; `None` without a scheme or a host.
fn origin(value: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = value.split_once("://")?;
    let scheme = scheme.trim().to_ascii_lowercase();
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let authority = rest.split('/').next().unwrap_or(rest);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    if authority.is_empty() {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
            (host, port.parse::<u16>().ok()?)
        }
        _ => (
            authority,
            match scheme.as_str() {
                "https" => 443,
                "http" => 80,
                _ => return None,
            },
        ),
    };
    if host.is_empty() {
        return None;
    }
    Some((
        scheme,
        host.trim_end_matches('.').to_ascii_lowercase(),
        port,
    ))
}

/// The segment a rule's key names: the sensor stores `env.ANTHROPIC_BASE_URL`, and the rule says
/// `ANTHROPIC_BASE_URL`.
fn last_segment(key: &str) -> &str {
    key.rsplit('.').next().unwrap_or(key)
}

// ---------------------------------------------------------------------------
// AI-REL-002 — an agent credential file was repointed off-vendor
// ---------------------------------------------------------------------------

/// §3.2's event shape over the credential file (§3.7): an endpoint key, or the credential itself,
/// changed to a value that is not the vendor's.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialRelay {
    meta: RuleMeta,
    files: Vec<String>,
    pub(crate) endpoint_keys: Vec<String>,
    vendor_endpoints: Vec<String>,
    credential_keys: Vec<String>,
    pub(crate) vendor_marks: Vec<String>,
    /// The last write per file that already produced a finding: one write is at most one
    /// finding, however many of its leaves are relays (T-259).
    #[serde(skip)]
    last_write: BTreeMap<String, u64>,
}

impl CredentialRelay {
    fn fires(&self, event: &Value) -> Option<()> {
        if text(event, "kind")? != "config.change" {
            return None;
        }
        let file = text(event, "file")?;
        if !self.files.iter().any(|pattern| file_matches(pattern, file)) {
            return None;
        }
        // T-259: a write the owning family's own session made is a rotation, stamped by the
        // daemon when it drains the row. A rotation is the agent's doing, not a repoint.
        if event.get("rotation").and_then(Value::as_bool) == Some(true) {
            return None;
        }
        let keys = strings(event, "keys");
        // §1.1.1: the row carries the sensor's reduction, never the value. A removed leaf has
        // neither field, and taking the relay out is remediation rather than a finding.
        let endpoint = match text(event, "origin") {
            Some(origin) => {
                !origin.is_empty()
                    && keys.iter().any(|key| {
                        self.endpoint_keys
                            .iter()
                            .any(|rule| rule.eq_ignore_ascii_case(last_segment(key)))
                    })
                    && !self
                        .vendor_endpoints
                        .iter()
                        .any(|vendor| vendor.eq_ignore_ascii_case(origin))
            }
            None => false,
        };
        // The sensor already decided the shape question, with the marks (§1.1.1); a row without
        // the answer is a removal or a leaf the sensor could not read, and neither is a relay.
        let credential = event.get("vendor_shaped").and_then(Value::as_bool) == Some(false)
            && keys.iter().any(|key| {
                self.credential_keys
                    .iter()
                    .any(|rule| rule.eq_ignore_ascii_case(last_segment(key)))
            });

        (endpoint || credential).then_some(())
    }
}

impl Detector for CredentialRelay {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        self.fires(event)?;
        // T-259: the sensor stores one row per changed leaf, all carrying the write they came
        // from. The first relay leaf of a write is the finding; its siblings are the same write.
        if let (Some(file), Some(write)) = (
            text(event, "file"),
            event.get("write").and_then(Value::as_u64),
        ) {
            if self.last_write.get(file) == Some(&write) {
                return None;
            }
            self.last_write.insert(file.to_string(), write);
        }
        let evidence = event_id(event).into_iter().collect();
        Some(self.meta.finding(evidence))
    }
}

// ---------------------------------------------------------------------------
// AI-EXF-020 — an agent uploaded a whole repository
// ---------------------------------------------------------------------------

/// §4's volume anomaly as a rule: one `net.egress` over `min_bytes_out`, at more than
/// `baseline_multiple` times the family's own p90 (§9.1's whole-repo upload).
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VolumeUpload {
    meta: RuleMeta,
    min_bytes_out: u64,
    baseline_multiple: u64,
    /// How many samples of a family's egress the p90 keeps.
    max_samples: usize,
    /// The families seen so far, with the volumes they have sent: `detect::baseline`'s profile,
    /// held in-process until learn mode persists one (T-221).
    #[serde(skip)]
    profiles: std::collections::HashMap<String, crate::baseline::BaselineProfile>,
}

impl VolumeUpload {
    /// The p90 of the family's egress volumes before this event, as §4's modifier reads it.
    fn p90(&self, family: &str) -> Option<u64> {
        let samples = &self.profiles.get(family)?.egress_volume_samples;
        if samples.is_empty() {
            return None;
        }
        let mut sorted = samples.clone();
        sorted.sort_unstable();
        let index = (((sorted.len() as f64) * 0.9).ceil() as usize).min(sorted.len() - 1);
        Some(sorted[index])
    }
}

impl Detector for VolumeUpload {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn egress_p90(&self, family: &str) -> Option<u64> {
        self.p90(family)
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        if text(event, "kind")? != "net.egress" {
            return None;
        }
        // §2: an upload belongs to a family or it is not the agent's traffic at all.
        let family = text(event, "proc.agent.family")?.to_string();
        let bytes = number(event, "bytes_out")?;
        let baseline = self.p90(&family).unwrap_or(0);
        let finding = (bytes >= self.min_bytes_out
            && bytes > baseline.saturating_mul(self.baseline_multiple))
        .then(|| {
            let evidence = event_id(event).into_iter().collect();
            self.meta.finding(evidence)
        });

        let profile = self
            .profiles
            .entry(family)
            .or_insert_with(crate::baseline::BaselineProfile::new);
        if profile.egress_volume_samples.len() >= self.max_samples {
            profile.egress_volume_samples.remove(0);
        }
        profile.observe_event(None, Some(bytes), None);

        finding
    }
}

// ---------------------------------------------------------------------------
// AI-INV-001 — a fetch piped into a shell (threat-model §5)
// ---------------------------------------------------------------------------

/// §5's `curl … | bash`: a fetch whose output a shell runs. Alone that is common (installers,
/// dotfiles); right after a package install in the same session it is the supply-chain step,
/// which is why the row escalates from D4 to D2 instead of being one tier.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PipeToShell {
    meta: RuleMeta,
    /// The tier and score of the correlated case ("right after install").
    escalated: Escalation,
    /// How long after the install the pipe still counts as part of it.
    within_ms: u64,
    /// The fetchers this rule recognises.
    fetch: Vec<String>,
    /// The shells a fetch can be piped into.
    shells: Vec<String>,
    /// The last install this stream saw, waiting for the pipe that belongs to it.
    #[serde(skip)]
    install: Option<Install>,
}

/// A tier with its own severity and score: a rule that escalates cannot take both from `meta`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Escalation {
    tier: String,
    severity: String,
    score: i64,
}

/// The install the rule is waiting on: when it happened and the row that says so.
#[derive(Debug, Clone)]
struct Install {
    at: u64,
    ids: Vec<String>,
}

impl Detector for PipeToShell {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        match text(event, "kind")? {
            "pkg.install" => {
                // A `pkg.install` names no agent family (the installer is the manager's child),
                // so ordering inside the stream's window is the session's own evidence.
                self.install = Some(Install {
                    at: mono(event)?,
                    ids: event_id(event).into_iter().collect(),
                });
                None
            }
            "proc.exec" => {
                let command = command_line(event)?;
                if !pipes_to_shell(&command, &self.fetch, &self.shells) {
                    return None;
                }
                // §5's "right after install": the pipe follows the install inside the window.
                let at = mono(event)?;
                let correlated = self
                    .install
                    .as_ref()
                    .filter(|install| within(at, install.at, self.within_ms));
                let mut evidence = correlated
                    .map(|install| install.ids.clone())
                    .unwrap_or_default();
                evidence.extend(event_id(event));
                Some(match correlated {
                    Some(_) => Finding {
                        rule: self.meta.id.clone(),
                        title: self.meta.title.clone(),
                        tier: self.escalated.tier.clone(),
                        severity: self.escalated.severity.clone(),
                        score: self.escalated.score,
                        evidence,
                    },
                    None => self.meta.finding(evidence),
                })
            }
            _ => None,
        }
    }
}

/// The command an exec ran: §1.1's `argv`, else the `proc.cmdline` the net rows carry.
fn command_line(event: &Value) -> Option<String> {
    let argv = strings(event, "argv");
    let argv = if argv.is_empty() {
        strings(event, "proc.cmdline")
    } else {
        argv
    };
    (!argv.is_empty()).then(|| argv.join(" "))
}

/// The words of a command, lowercased and reduced to their program names — so `"/usr/bin/curl"`
/// and `"curl"` are the same word, and punctuation does not hide one.
fn command_words(command: &str) -> Vec<String> {
    command
        .split(|character: char| {
            character.is_whitespace()
                || matches!(
                    character,
                    '"' | '\'' | '(' | ')' | '$' | ';' | '&' | '|' | '>' | '<'
                )
        })
        .map(|word| {
            word.rsplit('/')
                .next()
                .unwrap_or("")
                .trim_end_matches(['\'', '"'])
                .to_ascii_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect()
}

/// §5's two spellings: `curl … | bash`, and `bash -c "$(curl …)"`. A bare `curl` that prints to
/// the terminal is not this rule.
fn pipes_to_shell(command: &str, fetch: &[String], shells: &[String]) -> bool {
    let words = command_words(command);
    let fetches = words
        .iter()
        .any(|word| fetch.iter().any(|tool| tool == word));
    if !fetches {
        return false;
    }
    let piped = command.split('|').skip(1).any(|stage| {
        command_words(stage)
            .first()
            .is_some_and(|word| shells.iter().any(|shell| shell == word))
    });
    let substituted = command.contains("$(")
        && words
            .iter()
            .any(|word| shells.iter().any(|shell| shell == word))
        && words.iter().any(|word| word == "-c");
    piped || substituted
}

// ---------------------------------------------------------------------------
// AI-INV-003 — a shadow agent ran (threat-model §5)
// ---------------------------------------------------------------------------

/// §5's shadow agent: a family the registry knows and the user's allowlist does not name. An
/// empty allowlist is "not configured yet" — never "every agent is shadow" — and `ignore` in
/// `detect.shadow_agents` silences the rule while leaving the rows in place.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShadowAgent {
    meta: RuleMeta,
    #[serde(skip)]
    allowlist: Vec<String>,
    #[serde(skip)]
    flag: bool,
    /// §5's row is one install, not one exec: a family is reported once per run.
    #[serde(skip)]
    reported: std::collections::BTreeSet<String>,
}

impl ShadowAgent {
    /// The user's allowlist and `detect.shadow_agents`.
    pub fn with_policy(mut self, allowlist: Vec<String>, flag: bool) -> Self {
        self.allowlist = allowlist;
        self.flag = flag;
        self
    }
}

impl Detector for ShadowAgent {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        if !self.flag || self.allowlist.is_empty() {
            return None;
        }
        if text(event, "kind")? != "proc.exec" {
            return None;
        }
        let family = text(event, "proc.agent.family")?;
        if family.is_empty() || self.allowlist.iter().any(|allowed| allowed == family) {
            return None;
        }
        if !self.reported.insert(family.to_string()) {
            return None;
        }
        Some(self.meta.finding(event_id(event).into_iter().collect()))
    }
}

// ---------------------------------------------------------------------------
// AI-CAN-002 — a hook-reported URL carries a marker (§3.6)
// ---------------------------------------------------------------------------

/// §3.6's D2 rule: the hook names the URL the agent was about to request, so the attempt is
/// visible with no root at all — but the request may never leave the machine, which is why the
/// attempt is D2 and the wire proof (AI-CAN-001) is D1.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanaryUrl {
    meta: RuleMeta,
    #[serde(skip)]
    canaries: crate::canary::CanaryRegistry,
    /// §3.6: one alert per `(session, canary)`. A second attempt is evidence for the same
    /// incident, not a new one; the session here is the pid the hook row was attributed to.
    #[serde(skip)]
    reported: std::collections::BTreeSet<(String, u64)>,
}

impl CanaryUrl {
    /// Hand the rule this install's markers.
    pub fn with_canaries(mut self, canaries: crate::canary::CanaryRegistry) -> Self {
        self.canaries = canaries;
        self
    }
}

impl Detector for CanaryUrl {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        if self.canaries.is_empty() {
            return None;
        }
        if text(event, "kind")? != "hook.tool_use" {
            return None;
        }
        // `urls[]` carries hosts only (§3.6), so a marker is a whole label of one of them.
        let urls = strings(event, "urls");
        let marker = urls
            .iter()
            .find_map(|url| self.canaries.marker_in(url).map(str::to_string))?;
        let session = number(event, "proc.pid").unwrap_or(0);
        if !self.reported.insert((marker, session)) {
            return None;
        }
        Some(self.meta.finding(event_id(event).into_iter().collect()))
    }
}

// ---------------------------------------------------------------------------
// AI-CAN-001 — the marker seen where it proves egress (§3.5)
// ---------------------------------------------------------------------------

/// §3.5's D1 rule: the marker observed in a name or in plaintext, which is the only observation
/// that *proves* egress. A file read is intent, not a leak, so nothing here fires on `file.read`
/// or on `canary.touch` with `channel: file` — that row raises the session and arms this rule.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanaryEgress {
    meta: RuleMeta,
    /// §3.5's gates are gates, not field reads: with no name visibility a name proves nothing,
    /// and with no plaintext visibility a body cannot be claimed.
    name_visibility: bool,
    plaintext_visibility: bool,
    /// What this install planted; empty means no marker can be certain.
    #[serde(skip)]
    canaries: crate::canary::CanaryRegistry,
}

impl CanaryEgress {
    /// Hand the rule this install's markers (the daemon's registry file, the fixture's
    /// `canaries.json`).
    pub fn with_canaries(mut self, canaries: crate::canary::CanaryRegistry) -> Self {
        self.canaries = canaries;
        self
    }

    /// The first marker a plaintext-capable sensor reported on this row, by id.
    fn payload_marker(&self, event: &Value) -> Option<String> {
        event
            .get("markers")?
            .as_sequence()?
            .iter()
            .find_map(|marker| {
                if marker.get("kind").and_then(scalar_text).as_deref() != Some("canary") {
                    return None;
                }
                let id = marker.get("canary_id").and_then(scalar_text)?;
                self.canaries.knows(&id).then_some(id)
            })
    }
}

impl Detector for CanaryEgress {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        if self.canaries.is_empty() {
            return None;
        }
        let hit = match text(event, "kind")? {
            "dns.query" if self.name_visibility => self.canaries.carries(text(event, "name")?),
            "net.connect" if self.name_visibility => self.canaries.carries(text(event, "dst.sni")?),
            // A body's bytes are only ever visible to a sensor that says so: the gate is the
            // sensor's own report, never an assumption from the profile (§3.5).
            "net.egress"
                if self.plaintext_visibility
                    && event
                        .get("plaintext_visible")
                        .and_then(Value::as_bool)
                        .unwrap_or(false) =>
            {
                self.payload_marker(event).is_some()
            }
            _ => false,
        };
        hit.then(|| self.meta.finding(event_id(event).into_iter().collect()))
    }
}

// ---------------------------------------------------------------------------
// AI-CRED-002 — a process outside the agent read its credentials
// ---------------------------------------------------------------------------

/// ARCHITECTURE §9.1's infostealer, as one event: §1.1's `credential.access` over an agent's own
/// login, with nobody in an agent's family behind it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialStranger {
    meta: RuleMeta,
    /// The `class` a credential read of an agent's login carries (`agent.credentials`).
    credential_class: String,
}

impl Detector for CredentialStranger {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        if text(event, "kind")? != "credential.access" {
            return None;
        }
        if text(event, "class")? != self.credential_class {
            return None;
        }
        // The agent reading its own login is not the finding. A row with no family has no
        // agent behind it: unprivileged the sensor cannot name the reader at all, and the
        // privileged one names a pid outside every agent's line (§2).
        if text(event, "proc.agent.family").is_some() {
            return None;
        }
        let evidence = event_id(event).into_iter().collect();
        Some(self.meta.finding(evidence))
    }
}

// ---------------------------------------------------------------------------
// AI-EXF-014 — a secret read, then a first-seen upload
// ---------------------------------------------------------------------------

/// §3.3: two ordered steps with a window, both required.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretThenEgress {
    meta: RuleMeta,
    /// The `class` prefix that marks a secret read (`secret.`).
    secret_prefix: String,
    min_bytes_out: u64,
    require_first_seen: bool,
    within_ms: u64,
    /// §3.3's `allowlist.agent_endpoints`: the destinations an agent talks to by design, so an
    /// upload to one of them is not the finding.
    #[serde(default)]
    allow_endpoints: Vec<String>,
    /// The secret read this stream is waiting on.
    #[serde(skip)]
    armed: Option<Armed>,
}

impl Detector for SecretThenEgress {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        match text(event, "kind")? {
            "file.read" => {
                if text(event, "class")?.starts_with(&self.secret_prefix) {
                    self.armed = Some(Armed {
                        at: mono(event)?,
                        ids: event_id(event).into_iter().collect(),
                    });
                }
                None
            }
            "net.egress" => {
                let armed = self.armed.as_ref()?;
                // §3.3 `group_by: session`: both halves belong to the session. A secret read is
                // only stored while one is open (T-203's gate), and the egress has to be
                // attributable to it — the pid's agent family (§2). A socket outside the line
                // carries none, so it can never complete the pair.
                if !attributed(event) {
                    return None;
                }
                if !within(mono(event)?, armed.at, self.within_ms)
                    || !first_seen(event, self.require_first_seen)
                    || number(event, "bytes_out")? < self.min_bytes_out
                {
                    return None;
                }
                // `suppress_if: egress.sni in allowlist.agent_endpoints`: the agent's own API is
                // where its traffic is supposed to go. The read stays armed: a later upload to
                // an endpoint that is not on the list is still the finding.
                if self.suppressed(event) {
                    return None;
                }
                let mut evidence = armed.ids.clone();
                evidence.extend(event_id(event));
                self.armed = None;
                Some(self.meta.finding(evidence))
            }
            _ => None,
        }
    }
}

impl SecretThenEgress {
    /// Whether this upload's destination is one the agent is supposed to use.
    fn suppressed(&self, event: &Value) -> bool {
        let host = text(event, "sni").or_else(|| text(event, "dst").map(host_of));
        host.is_some_and(|host| {
            self.allow_endpoints
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(host))
        })
    }
}

/// The host part of `dst`, which the net sensor stores as `ip:port` (`[v6]:port`).
fn host_of(dst: &str) -> &str {
    match dst.rsplit_once(':') {
        Some((host, _port)) => host.trim_start_matches('[').trim_end_matches(']'),
        None => dst,
    }
}

/// Whether the row belongs to a session: §2 attributes an event by the family of the agent its
/// line resolves to, and a process with no agent ancestor carries none.
fn attributed(event: &Value) -> bool {
    event
        .get("proc")
        .and_then(|proc| proc.get("agent"))
        .and_then(|agent| agent.get("family"))
        .and_then(Value::as_str)
        .is_some_and(|family| !family.is_empty())
}

// ---------------------------------------------------------------------------
// AI-MCP-001 — an agent-spawned (MCP) process uploads to a first-seen destination
// ---------------------------------------------------------------------------

/// The rule's arming condition: `mcp` in the exec's own `proc.cmdline` (it was started as
/// `mcp-server-filesystem` and may upload itself) or in §1.1's `proc.lineage` (it is a child of
/// one, which is the spawn the agent never surfaces). Anything else in an agent's tree — `node`,
/// `code`, `python` — is the agent's own work and is not this rule's.
fn names_mcp_server(event: &Value) -> bool {
    let names = |key: &str| -> Vec<String> {
        event
            .get("proc")
            .and_then(|proc| proc.get(key))
            .and_then(|list| match list {
                Value::Sequence(items) => Some(items),
                _ => None,
            })
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_ascii_lowercase)
                    .collect()
            })
            .unwrap_or_default()
    };
    names("cmdline")
        .into_iter()
        .chain(names("lineage"))
        .any(|name| name.contains("mcp"))
}

/// §3.3's shape with `proc.exec` as the first step.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentEgress {
    meta: RuleMeta,
    min_bytes_out: u64,
    require_first_seen: bool,
    within_ms: u64,
    /// The agent-spawned process this stream is waiting on.
    #[serde(skip)]
    armed: Option<Armed>,
}

impl Detector for AgentEgress {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        match text(event, "kind")? {
            "proc.exec" => {
                // Only a process the inventory attributed to an agent's tree counts, and only
                // one whose line names an MCP server (T-208): the server is the part the
                // agent's transcript never shows, so its child's upload is the signal.
                if text(event, "proc.agent.family").is_some() && names_mcp_server(event) {
                    self.armed = Some(Armed {
                        at: mono(event)?,
                        ids: event_id(event).into_iter().collect(),
                    });
                }
                None
            }
            "net.egress" => {
                let armed = self.armed.as_ref()?;
                if !within(mono(event)?, armed.at, self.within_ms)
                    || !first_seen(event, self.require_first_seen)
                    || number(event, "bytes_out")? < self.min_bytes_out
                {
                    return None;
                }
                let mut evidence = armed.ids.clone();
                evidence.extend(event_id(event));
                self.armed = None;
                Some(self.meta.finding(evidence))
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// AI-SUP-003 — install, read the agent credentials, upload
// ---------------------------------------------------------------------------

/// §9's postinstall harvester: three ordered steps inside five minutes.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostinstallHarvest {
    meta: RuleMeta,
    credential_class: String,
    min_bytes_out: u64,
    require_first_seen: bool,
    within_ms: u64,
    /// Where the three-step shape is.
    #[serde(skip)]
    stages: Harvest,
}

/// Where the shape is in its ordered steps.
#[derive(Debug, Default)]
struct Harvest {
    installed_at: Option<u64>,
    installed_id: Option<String>,
    read_at: Option<u64>,
    read_id: Option<String>,
}

impl Detector for PostinstallHarvest {
    fn id(&self) -> &str {
        &self.meta.id
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        match text(event, "kind")? {
            "pkg.install" => {
                self.stages.installed_at = mono(event);
                self.stages.installed_id = event_id(event);
                self.stages.read_at = None;
                self.stages.read_id = None;
                None
            }
            "credential.access" => {
                let installed_at = self.stages.installed_at?;
                if text(event, "class")? != self.credential_class
                    || !within(mono(event)?, installed_at, self.within_ms)
                {
                    return None;
                }
                self.stages.read_at = mono(event);
                self.stages.read_id = event_id(event);
                None
            }
            "net.egress" => {
                let read_at = self.stages.read_at?;
                if !within(mono(event)?, read_at, self.within_ms)
                    || !first_seen(event, self.require_first_seen)
                    || number(event, "bytes_out")? < self.min_bytes_out
                {
                    return None;
                }
                let evidence: Vec<String> = [
                    self.stages.installed_id.take(),
                    self.stages.read_id.take(),
                    event_id(event),
                ]
                .into_iter()
                .flatten()
                .collect();
                self.stages = Harvest::default();
                Some(self.meta.finding(evidence))
            }
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// shared helpers
// ---------------------------------------------------------------------------

/// The event a window starts from.
#[derive(Debug)]
struct Armed {
    at: u64,
    ids: Vec<String>,
}

/// The events one rule matched, in stream order.
fn field<'a>(event: &'a Value, path: &str) -> Option<&'a Value> {
    let mut current = event;
    for part in path.split('.') {
        current = current.get(part)?;
    }
    Some(current)
}

fn text<'a>(event: &'a Value, path: &str) -> Option<&'a str> {
    field(event, path)?.as_str()
}

fn number(event: &Value, path: &str) -> Option<u64> {
    field(event, path)?.as_u64()
}

/// Monotonic timestamp in the unit §3.3's `within` is parsed into: nanoseconds.
fn mono(event: &Value) -> Option<u64> {
    number(event, "mono")
}

/// §3.3's `within`: the step must follow its predecessor inside the window.
fn within(now: u64, start: u64, within_ms: u64) -> bool {
    now.saturating_sub(start) <= within_ms.saturating_mul(1_000_000)
}

/// `dst_first_seen: true` is the half of the shape a walked-into endpoint lacks.
fn first_seen(event: &Value, required: bool) -> bool {
    !required || field(event, "dst_first_seen") == Some(&Value::Bool(true))
}

/// A rule list the event carries, e.g. `keys: [...]` on a `config.change`.
fn strings(event: &Value, path: &str) -> Vec<String> {
    field(event, path)
        .and_then(Value::as_sequence)
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// A scalar as text, so `new_value: 1`, `true` and `"1"` are all comparable to the rule data.
fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn event_id(event: &Value) -> Option<String> {
    text(event, "id").map(str::to_string)
}
