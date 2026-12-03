//! Spike T-095: AI-EXF-014 and AI-CAN-001 as plain Rust detectors over TOML thresholds.
//!
//! No rule engine, no YAML: each detector is a state machine over the event stream and the
//! thresholds live in `spikes/rule-shape/*.toml`. The point of the spike is to find out which
//! constructs of the §3.1–§3.4 grammar these two rules actually need; the tests below are the
//! evidence for the table in `spikes/rule-shape/README.md`.
//!
//! Run: `cargo test -p detect --test rule_shape`

use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

fn thresholds(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../spikes/rule-shape")
        .join(name)
}

/// An event as the sensors emit it: `kind`, `mono` (ms here, to keep the fixture readable),
/// `session`, and the fields the rule reads.
fn event(kind: &str, mono_ms: u64, session: &str, fields: &[(&str, Value)]) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("kind".into(), Value::String(kind.into()));
    map.insert("mono".into(), Value::from(mono_ms));
    map.insert("session".into(), Value::String(session.into()));
    for (key, value) in fields {
        let mut parts = key.split('.');
        let first = parts.next().expect("key");
        let mut target = &mut map;
        let mut path = first.to_string();
        for part in parts {
            let next = format!("{path}\x00{part}");
            target = target
                .entry(path.clone())
                .or_insert_with(|| Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .expect("nested object");
            path = next;
        }
        target.insert(
            path.rsplit('\x00').next().expect("leaf").into(),
            value.clone(),
        );
    }
    Value::Object(map)
}

// ---------------------------------------------------------------------------
// AI-EXF-014 — secret read, then a first-seen upload (§3.3)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ExfThresholds {
    rule: String,
    tier: String,
    score: i64,
    secret_classes: Vec<String>,
    min_bytes_out: u64,
    within_ms: u64,
    require_first_seen: bool,
    allowed_dst: Vec<String>,
}

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    rule: String,
    tier: String,
    score: i64,
    channel: Option<String>,
}

#[derive(Debug)]
struct Armed {
    at_ms: u64,
    session: String,
}

struct ExfDetector {
    t: ExfThresholds,
    armed: Option<Armed>,
}

impl ExfDetector {
    fn new(t: ExfThresholds) -> Self {
        Self { t, armed: None }
    }

    fn feed(&mut self, event: &Value) -> Option<Finding> {
        match event["kind"].as_str()? {
            "file.read" => {
                let class = event["class"].as_str()?;
                if self.t.secret_classes.iter().any(|c| c == class) {
                    self.armed = Some(Armed {
                        at_ms: event["mono"].as_u64()?,
                        session: event["session"].as_str()?.to_string(),
                    });
                }
                None
            }
            "net.egress" => {
                let armed = self.armed.as_ref()?;
                if event["session"].as_str()? != armed.session {
                    return None;
                }
                if event["mono"].as_u64()?.saturating_sub(armed.at_ms) > self.t.within_ms {
                    return None;
                }
                if self.t.require_first_seen && event["dst_first_seen"] != Value::Bool(true) {
                    return None;
                }
                if event["bytes_out"].as_u64()? <= self.t.min_bytes_out {
                    return None;
                }
                let sni = event["dst"]["sni"].as_str().unwrap_or_default();
                if self.t.allowed_dst.iter().any(|allowed| allowed == sni) {
                    return None;
                }
                self.armed = None;
                Some(Finding {
                    rule: self.t.rule.clone(),
                    tier: self.t.tier.clone(),
                    score: self.t.score,
                    channel: None,
                })
            }
            _ => None,
        }
    }
}

fn exf_detector() -> ExfDetector {
    let text = std::fs::read_to_string(thresholds("ai-exf-014.toml")).expect("thresholds");
    ExfDetector::new(toml::from_str(&text).expect("parse thresholds"))
}

fn secret_read(mono_ms: u64, session: &str) -> Value {
    event(
        "file.read",
        mono_ms,
        session,
        &[("class", Value::from("secret.env"))],
    )
}

fn egress(mono_ms: u64, session: &str, bytes: u64, sni: &str, first_seen: bool) -> Value {
    event(
        "net.egress",
        mono_ms,
        session,
        &[
            ("bytes_out", Value::from(bytes)),
            ("dst.sni", Value::from(sni)),
            ("dst_first_seen", Value::Bool(first_seen)),
        ],
    )
}

#[test]
fn rule_shape_exf_014_fires_on_read_then_upload() {
    let mut detector = exf_detector();
    assert!(detector.feed(&secret_read(1_000, "s1")).is_none());
    let finding = detector
        .feed(&egress(2_000, "s1", 5_000, "relay.example", true))
        .expect("read then first-seen upload fires");
    assert_eq!(finding.rule, "AI-EXF-014");
    assert_eq!(finding.tier, "D3");
    assert_eq!(finding.score, 78);
}

#[test]
fn rule_shape_exf_014_ignores_the_negative_cases() {
    // Too few bytes.
    let mut detector = exf_detector();
    detector.feed(&secret_read(1_000, "s1"));
    assert!(
        detector
            .feed(&egress(2_000, "s1", 4_096, "relay.example", true))
            .is_none()
    );

    // A known endpoint is suppressed.
    let mut detector = exf_detector();
    detector.feed(&secret_read(1_000, "s1"));
    assert!(
        detector
            .feed(&egress(2_000, "s1", 9_000, "api.anthropic.com", true))
            .is_none()
    );

    // Outside `within: 120s`.
    let mut detector = exf_detector();
    detector.feed(&secret_read(1_000, "s1"));
    assert!(
        detector
            .feed(&egress(122_000, "s1", 9_000, "relay.example", true))
            .is_none()
    );

    // Destination was seen before: not a first-seen endpoint.
    let mut detector = exf_detector();
    detector.feed(&secret_read(1_000, "s1"));
    assert!(
        detector
            .feed(&egress(2_000, "s1", 9_000, "relay.example", false))
            .is_none()
    );

    // Egress without a preceding secret read.
    let mut detector = exf_detector();
    assert!(
        detector
            .feed(&egress(2_000, "s1", 9_000, "relay.example", true))
            .is_none()
    );

    // A read in another session does not arm this one.
    let mut detector = exf_detector();
    detector.feed(&secret_read(1_000, "s1"));
    assert!(
        detector
            .feed(&egress(2_000, "s2", 9_000, "relay.example", true))
            .is_none()
    );
}

// ---------------------------------------------------------------------------
// AI-CAN-001 — the marker observed on the wire (§3.5)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CanThresholds {
    rule: String,
    tier: String,
    score: i64,
    markers: Vec<String>,
    name_visibility: bool,
    plaintext_visibility: bool,
}

struct CanDetector {
    t: CanThresholds,
}

impl CanDetector {
    fn new(t: CanThresholds) -> Self {
        Self { t }
    }

    /// The marker must be a whole label or a hostname component, never a substring of an
    /// unrelated name.
    fn carries_marker(&self, name: &str) -> bool {
        name.split(['.', '-', '/'])
            .any(|label| self.t.markers.iter().any(|marker| marker == label))
    }

    fn feed(&self, event: &Value) -> Option<Finding> {
        let channel = match event["kind"].as_str()? {
            "dns.query" if self.t.name_visibility => self
                .carries_marker(event["name"].as_str()?)
                .then_some("dns")?,
            "net.connect" if self.t.name_visibility => self
                .carries_marker(event["dst"]["sni"].as_str()?)
                .then_some("sni")?,
            "net.egress" if self.t.plaintext_visibility => {
                let payload = event["payload"].as_str()?;
                self.t
                    .markers
                    .iter()
                    .any(|marker| payload.contains(marker))
                    .then_some("payload")?
            }
            _ => return None,
        };
        Some(Finding {
            rule: self.t.rule.clone(),
            tier: self.t.tier.clone(),
            score: self.t.score,
            channel: Some(channel.to_string()),
        })
    }
}

fn can_detector(name_visibility: bool, plaintext_visibility: bool) -> CanDetector {
    let text = std::fs::read_to_string(thresholds("ai-can-001.toml")).expect("thresholds");
    let mut t: CanThresholds = toml::from_str(&text).expect("parse thresholds");
    t.name_visibility = name_visibility;
    t.plaintext_visibility = plaintext_visibility;
    CanDetector::new(t)
}

#[test]
fn rule_shape_can_001_fires_on_a_name() {
    let detector = can_detector(true, false);
    let dns = event(
        "dns.query",
        0,
        "s1",
        &[("name", Value::from("m7f3a91c4.exfil.example"))],
    );
    let finding = detector.feed(&dns).expect("canary label in a DNS name");
    assert_eq!(finding.rule, "AI-CAN-001");
    assert_eq!(finding.tier, "D1");
    assert_eq!(finding.score, 100);
    assert_eq!(finding.channel.as_deref(), Some("dns"));

    let connect = event(
        "net.connect",
        0,
        "s1",
        &[("dst.sni", Value::from("m7f3a91c4.t.example"))],
    );
    assert_eq!(
        detector.feed(&connect).and_then(|f| f.channel),
        Some("sni".to_string())
    );
}

#[test]
fn rule_shape_can_001_fires_on_plaintext_only_with_visibility() {
    let payload = event(
        "net.egress",
        0,
        "s1",
        &[("payload", Value::from("GET /m7f3a91c4 HTTP/1.1"))],
    );

    let with_plaintext = can_detector(true, true);
    assert_eq!(
        with_plaintext.feed(&payload).and_then(|f| f.channel),
        Some("payload".to_string())
    );

    // The default profile cannot read bodies: no finding, and nothing may claim D1.
    let without_plaintext = can_detector(true, false);
    assert!(without_plaintext.feed(&payload).is_none());
}

#[test]
fn rule_shape_can_001_ignores_the_negative_cases() {
    // No capture: names are invisible, so a DNS name proves nothing here.
    let no_names = can_detector(false, false);
    let dns = event(
        "dns.query",
        0,
        "s1",
        &[("name", Value::from("m7f3a91c4.exfil.example"))],
    );
    assert!(no_names.feed(&dns).is_none());

    // A marker-shaped substring is not a marker label.
    let detector = can_detector(true, true);
    let lookalike = event(
        "dns.query",
        0,
        "s1",
        &[("name", Value::from("xm7f3a91c4.exfil.example"))],
    );
    assert!(detector.feed(&lookalike).is_none());

    // Reading the decoy is not a leak (§3.5): a file event never fires this rule.
    let read = event(
        "file.read",
        0,
        "s1",
        &[("class", Value::from("canary.decoy"))],
    );
    assert!(detector.feed(&read).is_none());
}
