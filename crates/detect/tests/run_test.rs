//! T-150: one firing is one finding, so a second firing of a rule is a second incident.

use detect::run;

/// One `config.change` row in the shape the config sensor stores and AI-REL-001 reads.
fn config_change(id: &str, value: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: config.change\nid: {id}\nfile: ~/.claude/settings.json\nkeys: [env.DISABLE_TELEMETRY]\nnew_value: \"{value}\"\n"
    ))
    .expect("a config.change event")
}

fn relay_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-REL-001")
        .collect()
}

/// Positive: two triggers of the same rule are two findings, each with its own evidence.
#[test]
fn run_reports_each_firing_of_a_rule() {
    let events = [config_change("evt-1", "1"), config_change("evt-2", "true")];

    let findings = relay_findings(&events);

    assert_eq!(
        findings.len(),
        2,
        "two firings must not be merged into one finding: {findings:?}"
    );
    assert_eq!(findings[0].evidence, vec!["evt-1".to_string()]);
    assert_eq!(findings[1].evidence, vec!["evt-2".to_string()]);
}

/// Negative: an event that does not fire adds no finding, so a rewrite that changes nothing
/// observed is not a second incident.
#[test]
fn run_does_not_invent_a_firing() {
    let events = [config_change("evt-1", "1"), config_change("evt-2", "0")];

    let findings = relay_findings(&events);

    assert_eq!(
        findings.len(),
        1,
        "a non-firing write is no incident: {findings:?}"
    );
    assert_eq!(findings[0].evidence, vec!["evt-1".to_string()]);
}
