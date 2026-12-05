//! T-225: the branch that fired names the finding (detection-spec §3.2).
//!
//! Each case is a fixture replayed through `detect::shipped_detectors` — the same path the shipped
//! rules take — so a title cannot pass by being the only one written down anywhere.

use std::path::PathBuf;

use detect::{Finding, Fixture, RuleContext, run_with};

fn fixture_findings(case: &str) -> Vec<Finding> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules")
        .join(case);
    let fixture = Fixture::load(&path).expect("load the fixture");
    let events: Vec<serde_yaml::Value> = fixture
        .events
        .iter()
        .map(|event| serde_yaml::to_value(event).expect("an event converts"))
        .collect();
    run_with(&events, &RuleContext::default())
}

fn rel_001(findings: &[Finding]) -> &Finding {
    let found: Vec<&Finding> = findings
        .iter()
        .filter(|finding| finding.rule == "AI-REL-001")
        .collect();
    assert_eq!(found.len(), 1, "one AI-REL-001 finding, got {findings:?}");
    found[0]
}

/// Positive: a Codex sandbox switched off is titled for the sandbox, not for an endpoint.
#[test]
fn rel_001_title_sandbox_branch_names_the_sandbox() {
    let findings = fixture_findings("AI-REL-001/positive-sandbox.json");
    let finding = rel_001(&findings);
    assert_eq!(finding.title, "Agent sandbox switched off");
    assert_eq!(
        finding.tier, "D2",
        "the branch title does not move the tier"
    );
    assert_eq!(finding.score, 82);
}

/// Positive: a silenced telemetry flag is titled for telemetry.
#[test]
fn rel_001_title_telemetry_branch_names_the_silenced_telemetry() {
    let findings = fixture_findings("AI-REL-001/positive-telemetry.json");
    let finding = rel_001(&findings);
    assert_eq!(finding.title, "Agent telemetry silenced");
}

/// Negative: an endpoint delta keeps the endpoint title, so the sandbox's title cannot be the one
/// every branch carries.
#[test]
fn rel_001_title_endpoint_branch_keeps_the_endpoint_title() {
    let findings = fixture_findings("AI-REL-001/positive-base-url.json");
    let finding = rel_001(&findings);
    assert_eq!(
        finding.title,
        "AI CLI endpoint redirected away from the vendor"
    );
    assert_ne!(finding.title, "Agent sandbox switched off");
}
