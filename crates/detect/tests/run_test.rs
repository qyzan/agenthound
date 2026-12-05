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

/// A `file.read` of a secret in the shape the secret watcher stores (T-203).
fn secret_read(id: &str, mono: u64) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: file.read\nid: {id}\nmono: {mono}\npath: ~/.aws/credentials\nclass: secret.cloud\nreader: session\n"
    ))
    .expect("a file.read event")
}

/// A `net.egress` row as the net sensor stores it (T-201), attributable to a session when
/// `family` is set.
fn egress(
    id: &str,
    mono: u64,
    family: Option<&str>,
    dst: &str,
    first_seen: bool,
) -> serde_yaml::Value {
    let agent = match family {
        Some(family) => format!("  agent:\n    family: {family}\n"),
        None => String::new(),
    };
    serde_yaml::from_str(&format!(
        "kind: net.egress\nid: {id}\nmono: {mono}\nproc:\n  pid: 4242\n{agent}dst: \"{dst}\"\nbytes_out: 20001\nbytes_in: 0\ndst_first_seen: {first_seen}\n"
    ))
    .expect("a net.egress event")
}

fn exfil_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-EXF-014")
        .collect()
}

/// Positive: a session's secret read followed by its first-seen upload, inside the window.
#[test]
fn run_exfil_fires_on_a_session_read_then_upload() {
    let events = [
        secret_read("evt-1", 1_000),
        egress("evt-2", 2_000, Some("claude-code"), "203.0.113.9:443", true),
    ];

    let findings = exfil_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].evidence,
        vec!["evt-1".to_string(), "evt-2".to_string()],
        "the finding cites both halves"
    );
}

/// Negative: §3.3's `group_by: session` — an upload with no agent in its line is not the
/// session's egress, even with the secret read earlier.
#[test]
fn run_exfil_ignores_an_upload_outside_the_session() {
    let events = [
        secret_read("evt-1", 1_000),
        egress("evt-2", 2_000, None, "203.0.113.9:443", true),
    ];

    assert!(
        exfil_findings(&events).is_empty(),
        "a socket outside the session's line carries no family"
    );
}

/// Negative: `suppress_if: egress.sni in allowlist.agent_endpoints` — the agent talking to its
/// own API is not exfiltration, and the read stays armed for a later upload elsewhere.
#[test]
fn run_exfil_suppresses_a_declared_endpoint_and_keeps_the_read_armed() {
    let suppressed = serde_yaml::from_str(
        "kind: net.egress\nid: evt-2\nmono: 2000\nproc:\n  pid: 4242\n  agent:\n    family: claude-code\ndst: \"203.0.113.9:443\"\nsni: api.anthropic.com\nbytes_out: 20001\nbytes_in: 0\ndst_first_seen: true\n",
    )
    .expect("an egress row with an sni");
    let real = egress(
        "evt-3",
        3_000,
        Some("claude-code"),
        "198.51.100.4:8443",
        true,
    );

    let findings = exfil_findings(&[secret_read("evt-1", 1_000), suppressed, real]);

    assert_eq!(
        findings.len(),
        1,
        "only the undeclared upload fires: {findings:?}"
    );
    assert_eq!(
        findings[0].evidence,
        vec!["evt-1".to_string(), "evt-3".to_string()]
    );
}
