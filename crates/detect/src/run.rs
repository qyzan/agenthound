//! The detection entry point: an event stream in, findings out.
//!
//! The shipped set is four detectors (`crate::rules`, ADR-0008), fed every stored event in
//! stream order. One finding per rule per stream is enough here: merging and dedupe across
//! sessions belong to the alert layer (`detection-spec.md` §6).

use serde_yaml::Value;

use crate::rules::{AgentEgress, ConfigRelay, Detector, PostinstallHarvest, SecretThenEgress};

/// The shipped rule data (`rules/detection/*.toml`).
///
/// Embedded rather than read from disk: the daemon has no rule-bundle path yet
/// (`detection-spec.md` §8 step 6), so the four v0.1 rules travel with the code that ships them.
const SHIPPED_DATA: [&str; 4] = [
    include_str!("../../../rules/detection/AI-EXF-014.toml"),
    include_str!("../../../rules/detection/AI-MCP-001.toml"),
    include_str!("../../../rules/detection/AI-REL-001.toml"),
    include_str!("../../../rules/detection/AI-SUP-003.toml"),
];

/// The shipped detector set. A rule whose data does not parse is a build defect, not a runtime
/// condition: `cargo test -p detect` parses the same text.
pub fn shipped_detectors() -> Vec<Box<dyn Detector>> {
    vec![
        Box::new(parse_data::<SecretThenEgress>(SHIPPED_DATA[0])),
        Box::new(parse_data::<AgentEgress>(SHIPPED_DATA[1])),
        Box::new(parse_data::<ConfigRelay>(SHIPPED_DATA[2])),
        Box::new(parse_data::<PostinstallHarvest>(SHIPPED_DATA[3])),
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

/// Run the shipped detectors over the events, in stream order, and return their findings.
pub fn run(events: &[Value]) -> Vec<Finding> {
    let mut detectors = shipped_detectors();
    let mut findings: Vec<Finding> = Vec::new();

    for event in events {
        for detector in &mut detectors {
            if let Some(finding) = detector.feed(event) {
                record(&mut findings, finding);
            }
        }
    }

    findings
}

/// Record one firing, keeping every evidence id the rule matched.
fn record(findings: &mut Vec<Finding>, finding: Finding) {
    if let Some(existing) = findings
        .iter_mut()
        .find(|existing| existing.rule == finding.rule)
    {
        for id in finding.evidence {
            if !existing.evidence.contains(&id) {
                existing.evidence.push(id);
            }
        }
        return;
    }

    findings.push(finding);
}
