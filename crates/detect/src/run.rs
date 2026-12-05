//! The detection entry point: an event stream in, findings out.
//!
//! The shipped set is nine detectors (`crate::rules`, ADR-0008), fed every stored event in
//! stream order. Every firing is its own finding (T-150): merging firings of one rule would
//! hand the alert layer one incident whose evidence keeps growing, and a second relay in
//! another file would reuse the first incident's id (`detection-spec.md` §6).

use serde_yaml::Value;

use crate::canary::CanaryRegistry;
use crate::rules::{
    AgentEgress, CanaryEgress, CanaryUrl, ConfigRelay, CredentialRelay, CredentialStranger,
    Detector, PostinstallHarvest, SecretThenEgress, VolumeUpload,
};

/// The shipped rule data (`rules/detection/*.toml`).
///
/// Embedded rather than read from disk: the daemon has no rule-bundle path yet
/// (`detection-spec.md` §8 step 6), so the four v0.1 rules travel with the code that ships them.
const SHIPPED_DATA: [&str; 9] = [
    include_str!("../../../rules/detection/AI-CAN-001.toml"),
    include_str!("../../../rules/detection/AI-CAN-002.toml"),
    include_str!("../../../rules/detection/AI-CRED-002.toml"),
    include_str!("../../../rules/detection/AI-EXF-014.toml"),
    include_str!("../../../rules/detection/AI-EXF-020.toml"),
    include_str!("../../../rules/detection/AI-MCP-001.toml"),
    include_str!("../../../rules/detection/AI-REL-001.toml"),
    include_str!("../../../rules/detection/AI-REL-002.toml"),
    include_str!("../../../rules/detection/AI-SUP-003.toml"),
];

/// The shipped detector set. A rule whose data does not parse is a build defect, not a runtime
/// condition: `cargo test -p detect` parses the same text.
pub fn shipped_detectors() -> Vec<Box<dyn Detector>> {
    shipped_detectors_with(&CanaryRegistry::new())
}

/// The same set, with this install's planted markers handed to the one rule that reads them.
pub fn shipped_detectors_with(canaries: &CanaryRegistry) -> Vec<Box<dyn Detector>> {
    vec![
        Box::new(parse_data::<CanaryEgress>(SHIPPED_DATA[0]).with_canaries(canaries.clone())),
        Box::new(parse_data::<CanaryUrl>(SHIPPED_DATA[1]).with_canaries(canaries.clone())),
        Box::new(parse_data::<CredentialStranger>(SHIPPED_DATA[2])),
        Box::new(parse_data::<SecretThenEgress>(SHIPPED_DATA[3])),
        Box::new(parse_data::<VolumeUpload>(SHIPPED_DATA[4])),
        Box::new(parse_data::<AgentEgress>(SHIPPED_DATA[5])),
        Box::new(parse_data::<ConfigRelay>(SHIPPED_DATA[6])),
        Box::new(parse_data::<CredentialRelay>(SHIPPED_DATA[7])),
        Box::new(parse_data::<PostinstallHarvest>(SHIPPED_DATA[8])),
    ]
}

fn parse_data<T>(text: &str) -> T
where
    T: for<'de> serde::Deserialize<'de>,
{
    toml::from_str(text).expect("a shipped rule's data must parse")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub title: String,
    pub tier: String,
    pub severity: String,
    pub score: i64,
    /// Ids of the events that made this rule fire, in stream order. The alert envelope links
    /// these so the user can audit the decision (§7).
    pub evidence: Vec<String>,
}

/// Run the shipped detectors over the events, in stream order, and return one finding per
/// firing.
///
/// Two firings of the same rule are two findings: their evidence is what made each one fire, so
/// the alert layer can key an incident on it without a later firing rewriting the earlier id.
pub fn run(events: &[Value]) -> Vec<Finding> {
    run_with(events, &CanaryRegistry::new())
}

/// The same run, with this install's markers: no registry, no D1 canary finding — a rule that
/// cannot be certain must not claim certainty (§3.5).
pub fn run_with(events: &[Value], canaries: &CanaryRegistry) -> Vec<Finding> {
    let mut detectors = shipped_detectors_with(canaries);
    let mut findings: Vec<Finding> = Vec::new();

    for event in events {
        for detector in &mut detectors {
            if let Some(finding) = detector.feed(event) {
                findings.push(finding);
            }
        }
    }

    findings
}
