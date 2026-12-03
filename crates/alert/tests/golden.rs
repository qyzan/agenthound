//! T-044: Golden payloads per sink with insta snapshots + redaction scan.
//!
//! Verifies that renderer outputs are stable (golden payloads) and that no
//! secret values or raw paths leak at `minimal` privacy level.
//!
//! Run with: cargo test -p alert --test golden

use alert::*;

/// Test alert envelope with planted secret values for redaction testing.
fn make_test_alert(severity: Severity) -> AlertEnvelope {
    AlertEnvelope {
        schema: ENVELOPE_SCHEMA.to_string(),
        alert_id: "test-001".to_string(),
        incident_id: "inc-test".to_string(),
        created_at: "2026-12-02T00:00:00Z".to_string(),
        severity,
        score: 82,
        tier: "D2".to_string(),
        confidence: Confidence::Likely,
        rule: RuleRef {
            id: "AI-REL-001".to_string(),
            version: 1,
        },
        title: "Test alert repointed to unknown relay".to_string(),
        agent: AgentInfo {
            family: "claude-code".to_string(),
            version: "2.1.4".to_string(),
            install: "/opt/anthropic/claude".to_string(),
            binary_hash: "sha256:9ab1def234567890abcdef1234567890abcdef1234567890abcdef1234567890"
                .to_string(),
        },
        subject: SubjectInfo {
            kind: "endpoint".to_string(),
            value: "api.anthropic.com".to_string(),
            first_seen: "2026-12-02T00:00:00Z".to_string(),
            allowlisted: false,
        },
        evidence: vec![
            "ev_1".to_string(),
            "secret.key".to_string(),
            "/home/user/.anthropic/config".to_string(),
        ],
        actions: vec!["rotate_anthropic_key".to_string()],
        privacy: PrivacyLevel::Minimal,
        machine: MachineInfo {
            host: "laptop-7".to_string(),
            os: "linux".to_string(),
            ah_version: "0.1.3".to_string(),
        },
    }
}

/// Values planted in the envelope that must not appear in minimal-privacy payloads.
const PLANTED_VALUES: &[&str] = &[
    "secret.key",
    "/home/user/.anthropic/config",
    "sha256:9ab1def234567890abcdef1234567890abcdef1234567890abcdef1234567890",
    "/opt/anthropic/claude",
];

#[test]
fn redaction_scan_minimal_privacy() {
    let envelope = make_test_alert(Severity::Critical);
    let payloads = [
        (
            "slack",
            SlackSink::new("https://hooks.slack.com/test").render(&envelope),
        ),
        (
            "telegram",
            TelegramSink::new("bot_token", "chat_id").render(&envelope),
        ),
        (
            "webhook",
            WebhookSink::new("https://example.com/webhook").render(&envelope),
        ),
    ];

    for (name, payload) in &payloads {
        for value in PLANTED_VALUES {
            assert!(
                !payload.contains(value),
                "{} payload should not contain planted value: {}",
                name,
                value
            );
        }
    }
}

#[test]
fn golden_slack_render() {
    let envelope = make_test_alert(Severity::High);
    let payload = SlackSink::new("https://hooks.slack.com/test").render(&envelope);
    insta::assert_snapshot!(payload);
}

#[test]
fn golden_telegram_render() {
    let envelope = make_test_alert(Severity::High);
    let payload = TelegramSink::new("bot_token", "chat_id").render(&envelope);
    insta::assert_snapshot!(payload);
}

#[test]
fn golden_webhook_render() {
    let envelope = make_test_alert(Severity::High);
    let payload = WebhookSink::new("https://example.com/webhook").render(&envelope);
    insta::assert_snapshot!(payload);
}

#[test]
fn golden_file_sink_render() {
    let temp_dir = std::env::temp_dir().join("agenthound-golden-test");
    let _ = std::fs::create_dir_all(&temp_dir);
    let alert_file = temp_dir.join("alerts.jsonl");
    let _ = std::fs::remove_file(&alert_file);

    let mut sink = FileSink::new(&alert_file).expect("should create file sink");
    let envelope = make_test_alert(Severity::High);
    sink.write_alert(&envelope).expect("should write alert");

    let contents = std::fs::read_to_string(&alert_file).expect("should read alert file");
    insta::assert_snapshot!(contents);

    let _ = std::fs::remove_file(&alert_file);
    let _ = std::fs::remove_dir(&temp_dir);
}
