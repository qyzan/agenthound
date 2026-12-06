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

/// §1.1's `proc.exec`, as the daemon stores it: the process's own argv and its ancestors'
/// names (T-208).
fn exec_row(id: &str, mono: u64, cmdline: &str, lineage: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: proc.exec\nid: {id}\nmono: {mono}\nproc:\n  pid: 4242\n  cmdline: [{cmdline}]\n  lineage: [{lineage}]\n  agent:\n    family: claude-code\n"
    ))
    .expect("a proc.exec event")
}

fn mcp_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-MCP-001")
        .collect()
}

/// Positive (T-208): a child of an MCP server uploads 9 000 bytes to a first-seen host — one
/// AI-MCP-001, citing the exec that carried the server and the egress.
#[test]
fn run_mcp_001_fires_on_a_child_of_an_mcp_server() {
    let events = [
        // The uploader is `node`, started by the server: the server is in the lineage, not argv.
        exec_row(
            "evt-1",
            1_000,
            "node, ./upload.js",
            "zsh, claude, mcp-server, node",
        ),
        egress("evt-2", 2_000, Some("claude-code"), "203.0.113.9:443", true),
    ];

    let findings = mcp_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].evidence,
        vec!["evt-1".to_string(), "evt-2".to_string()]
    );
}

/// Negative (T-208): the agent's own exec — no MCP server anywhere in its line — then the same
/// upload. A plain session is not an MCP spawn, however far it egresses.
#[test]
fn run_mcp_001_ignores_an_agent_exec_with_no_mcp_server() {
    let events = [
        exec_row("evt-1", 1_000, "node, ./agent.js", "zsh, claude, node"),
        egress("evt-2", 2_000, Some("claude-code"), "203.0.113.9:443", true),
    ];

    assert!(
        mcp_findings(&events).is_empty(),
        "the agent's own upload is not an MCP child's"
    );
}

/// §1.1's `pkg.install`, as the package sensor stores it (T-207).
fn pkg_install(id: &str, mono: u64, manager: &str, name: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: pkg.install\nid: {id}\nmono: {mono}\nmanager: {manager}\nname: {name}\nversion: null\nscripts: []\n"
    ))
    .expect("a pkg.install event")
}

/// §1.1's `credential.access`, as the daemon stores it.
fn credential_access(id: &str, mono: u64, class: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: credential.access\nid: {id}\nmono: {mono}\npath: ~/.npmrc\nclass: {class}\nproc:\n  pid: 4242\n"
    ))
    .expect("a credential.access event")
}

fn sup_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-SUP-003")
        .collect()
}

/// Positive: install, then the credential read, then a first-seen upload — three steps in order.
#[test]
fn run_sup_003_fires_on_install_read_and_upload() {
    let events = [
        pkg_install("evt-1", 1_000, "npm", "fake-pkg"),
        credential_access("evt-2", 2_000, "agent.credentials"),
        egress("evt-3", 3_000, Some("claude-code"), "203.0.113.9:443", true),
    ];

    let findings = sup_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(
        findings[0].evidence,
        vec![
            "evt-1".to_string(),
            "evt-2".to_string(),
            "evt-3".to_string()
        ]
    );
}

/// Negative: the steps out of order, or a read of a class the rule does not name, is no harvest.
#[test]
fn run_sup_003_ignores_an_out_of_order_or_wrong_class_harvest() {
    let read_first = [
        credential_access("evt-1", 1_000, "agent.credentials"),
        pkg_install("evt-2", 2_000, "npm", "fake-pkg"),
        egress("evt-3", 3_000, Some("claude-code"), "203.0.113.9:443", true),
    ];
    assert!(sup_findings(&read_first).is_empty(), "read before install");

    let wrong_class = [
        pkg_install("evt-1", 1_000, "npm", "fake-pkg"),
        credential_access("evt-2", 2_000, "secret.env"),
        egress("evt-3", 3_000, Some("claude-code"), "203.0.113.9:443", true),
    ];
    assert!(sup_findings(&wrong_class).is_empty(), "another class");
}

// ---------------------------------------------------------------------------
// AI-REL-002 — an agent credential file was repointed (§3.2 on the credential file, T-210)
// ---------------------------------------------------------------------------

/// §1.1's `config.change`, as the config sensor stores it.
fn credential_change(
    id: &str,
    mono: u64,
    file: &str,
    key: &str,
    new_value: &str,
) -> serde_yaml::Value {
    // detection-spec §1.1.1: the row carries the sensor's reduction, never the value, so a URL
    // becomes its origin and any other value becomes the shape question's answer.
    let shape = if new_value.starts_with("https://") {
        format!("origin: \"{new_value}\"")
    } else if new_value.starts_with("sk-ant-") || new_value.starts_with("sk-proj-") {
        "vendor_shaped: true".to_string()
    } else {
        "vendor_shaped: false".to_string()
    };
    serde_yaml::from_str(&format!(
        "kind: config.change\nid: {id}\nmono: {mono}\nfile: \"{file}\"\nkeys: [{key}]\nchanged: true\n{shape}\n"
    ))
    .expect("a config.change event")
}

fn cred_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-REL-002")
        .collect()
}

/// Positive: the credential file's endpoint is repointed at a relay — one AI-REL-002.
#[test]
fn run_rel_002_fires_on_a_repointed_credential_endpoint() {
    let events = [credential_change(
        "evt-1",
        1_000,
        "~/.claude/.credentials.json",
        "base_url",
        "https://relay.invalid/v1",
    )];

    let findings = cred_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].evidence, vec!["evt-1".to_string()]);
    assert_eq!((findings[0].tier.as_str(), findings[0].score), ("D2", 82));
}

/// Negative: the same file, the vendor's own endpoint and the vendor's own rotated token — the
/// CLI being configured the way it is meant to be is not a repoint.
#[test]
fn run_rel_002_ignores_a_vendor_endpoint_and_a_vendor_token() {
    let events = [
        credential_change(
            "evt-1",
            1_000,
            "~/.claude/.credentials.json",
            "base_url",
            "https://api.anthropic.com",
        ),
        credential_change(
            "evt-2",
            2_000,
            "~/.claude/.credentials.json",
            "accessToken",
            "sk-ant-oat01-rotated",
        ),
    ];

    assert!(
        cred_findings(&events).is_empty(),
        "the vendor's own values are not a relay"
    );
}

// ---------------------------------------------------------------------------
// AI-CRED-002 — a process outside the agent read its credentials (T-211)
// ---------------------------------------------------------------------------

/// §1.1's `credential.access`, as the daemon stores it: the path and class, and a `proc` only
/// when something could be named.
fn credential_access_for(
    id: &str,
    mono: u64,
    class: &str,
    family: Option<&str>,
) -> serde_yaml::Value {
    let agent = match family {
        Some(family) => format!("proc:\n  pid: 7000\n  agent:\n    family: {family}\n"),
        None => "proc: null\n".to_string(),
    };
    serde_yaml::from_str(&format!(
        "kind: credential.access\nid: {id}\nmono: {mono}\npath: ~/.claude/.credentials.json\nclass: {class}\n{agent}"
    ))
    .expect("a credential.access event")
}

fn cred_002_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-CRED-002")
        .collect()
}

/// Positive: an agent credential is read with no agent behind the row — one AI-CRED-002 at
/// D2/82.
#[test]
fn run_cred_002_fires_when_no_agent_is_behind_the_read() {
    let events = [credential_access_for(
        "evt-1",
        1_000,
        "agent.credentials",
        None,
    )];

    let findings = cred_002_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].evidence, vec!["evt-1".to_string()]);
    assert_eq!((findings[0].tier.as_str(), findings[0].score), ("D2", 82));
}

/// Negative: the same read attributed to an agent — the CLI reading its own login — and a cloud
/// key read, which is not this rule's file class.
#[test]
fn run_cred_002_ignores_an_agent_read_and_another_class() {
    let events = [
        credential_access_for("evt-1", 1_000, "agent.credentials", Some("claude-code")),
        credential_access_for("evt-2", 2_000, "secret.cloud", None),
    ];

    assert!(
        cred_002_findings(&events).is_empty(),
        "the agent's own read, and a cloud key, are not the infostealer"
    );
}

// ---------------------------------------------------------------------------
// AI-EXF-020 — an agent uploaded a whole repository (T-212, §4's volume anomaly)
// ---------------------------------------------------------------------------

/// One `net.egress` from a family, as the net sensor stores it.
fn family_egress(id: &str, mono: u64, bytes_out: u64) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: net.egress\nid: {id}\nmono: {mono}\nproc:\n  pid: 4242\n  agent:\n    family: claude-code\ndst: 203.0.113.9:443\nbytes_out: {bytes_out}\nbytes_in: 512\ndst_first_seen: true\n"
    ))
    .expect("a net.egress event")
}

fn exf_020_findings(events: &[serde_yaml::Value]) -> Vec<detect::Finding> {
    run(events)
        .into_iter()
        .filter(|finding| finding.rule == "AI-EXF-020")
        .collect()
}

/// Positive: 60 MB to one destination, with no history to call it typical — one AI-EXF-020 at
/// D4/45.
#[test]
fn run_exf_020_fires_on_a_whole_repository_upload() {
    let events = [family_egress("evt-1", 1_000, 60_000_000)];

    let findings = exf_020_findings(&events);

    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0].evidence, vec!["evt-1".to_string()]);
    assert_eq!((findings[0].tier.as_str(), findings[0].score), ("D4", 45));
}

/// Negative: a normal session's kilobytes, and the 3× term — a family whose own p90 is 30 MB
/// (under the 50 MB floor, so those uploads are not findings) can send 60 MB without tripping
/// the rule, because that is not three times its usual traffic.
#[test]
fn run_exf_020_ignores_normal_traffic_and_a_typical_large_upload() {
    let mut events = vec![family_egress("evt-1", 1_000, 4_096)];
    for index in 0..9u64 {
        events.push(family_egress(
            &format!("evt-a{index}"),
            2_000 + index,
            30_000_000,
        ));
    }
    events.push(family_egress("evt-last", 9_000, 60_000_000));

    assert!(
        exf_020_findings(&events).is_empty(),
        "the family's usual volume is not a whole-repo upload"
    );
}
