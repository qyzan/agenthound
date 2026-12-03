//! T-043: Headless mode integration test.
//!
//! Verifies that the alert subsystem works without a UI:
//!   - File sink writes alerts as JSONL
//!   - Delivery manager handles synthetic critical alerts
//!   - Spool and retry work in headless context
//!   - Dead-man switch heartbeat works
//!
//! Run with: cargo test -p alert --test headless

use alert::*;
use std::fs;
use std::io::Read;

fn make_synthetic_critical() -> AlertEnvelope {
    AlertEnvelope {
        schema: ENVELOPE_SCHEMA.to_string(),
        alert_id: "headless-test-001".to_string(),
        incident_id: "inc-headless".to_string(),
        created_at: "2026-12-02T00:00:00Z".to_string(),
        severity: Severity::Critical,
        score: 100,
        tier: "D1".to_string(),
        confidence: Confidence::Certain,
        rule: RuleRef {
            id: "AI-CAN-001".to_string(),
            version: 1,
        },
        title: "Headless test alert".to_string(),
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

#[test]
fn headless_file_sink_writes_alert() {
    let temp_dir = std::env::temp_dir().join("agenthound-headless-test");
    let _ = fs::create_dir_all(&temp_dir);
    let alert_file = temp_dir.join("alerts.jsonl");

    // Clean up from previous runs
    let _ = fs::remove_file(&alert_file);

    let mut sink = FileSink::new(&alert_file).expect("should create file sink");
    let envelope = make_synthetic_critical();
    sink.write_alert(&envelope).expect("should write alert");

    // Verify the file was written
    let mut contents = String::new();
    let mut file = fs::File::open(&alert_file).expect("should open file");
    file.read_to_string(&mut contents)
        .expect("should read file");

    assert!(!contents.is_empty(), "file should not be empty");
    assert!(
        contents.contains("headless-test-001"),
        "should contain alert id"
    );
    assert!(
        contents.contains("agenthound.alert/v1"),
        "should contain schema"
    );

    // Clean up
    let _ = fs::remove_file(&alert_file);
    let _ = fs::remove_dir(&temp_dir);
}

#[test]
fn headless_delivery_manager_handles_critical() {
    let config = DeliveryConfig::defaults();
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000, 5_000, 30_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    let envelope = make_synthetic_critical();
    spool.enqueue(envelope.clone()).expect("should enqueue");

    let mut delivery = DeliveryManager::new(spool, config);

    // Critical alerts are exempt from cooldown, so should deliver
    let entry = delivery.try_deliver(0, None);
    assert!(
        entry.is_some(),
        "critical alert should be deliverable in headless mode"
    );
}

#[test]
fn headless_spool_retries_on_failure() {
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![0, 0, 0], // no delay for testing
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    let envelope = make_synthetic_critical();
    spool.enqueue(envelope).expect("should enqueue");

    // First delivery attempt
    let entry = spool.next_entry(0);
    assert!(entry.is_some(), "should have entry");

    // Record failure
    spool.record_failure(0, 0, DeliveryStatus::Retryable);
    assert_eq!(spool.entries[0].attempts, 1, "attempts should increment");

    // Entry should still be in spool (parked or retrying)
    assert_eq!(
        spool.entries.len(),
        1,
        "entry should remain in spool after failure"
    );
}

#[test]
fn headless_dead_man_heartbeat() {
    // Test 1: heartbeat due when last was far in the past
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000, 5_000, 30_000],
        dead_man_interval_mono: Some(1), // 1 mono unit for testing
        dead_man_url: Some("https://example.com/heartbeat".to_string()),
        dead_man_secret: Some("secret".to_string()),
    };
    let mut spool = BoundedSpool::new(spool_config);

    // Initially, no heartbeat should be due (last set to far future)
    spool.dead_man_last_heartbeat = u64::MAX - 1000;
    assert!(!spool.check_dead_man_heartbeat());

    // Set last heartbeat to 0 (far in the past)
    spool.dead_man_last_heartbeat = 0;

    // Now a heartbeat should be due
    assert!(spool.check_dead_man_heartbeat(), "heartbeat should be due");

    // Test 2: heartbeat not due immediately after recording
    let spool_config2 = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000, 5_000, 30_000],
        dead_man_interval_mono: Some(3_600_000_000_000), // 1 hour for testing
        dead_man_url: Some("https://example.com/heartbeat".to_string()),
        dead_man_secret: Some("secret".to_string()),
    };
    let mut spool2 = BoundedSpool::new(spool_config2);

    // Record heartbeat
    spool2.record_heartbeat();

    // Check that heartbeat is not due immediately
    assert!(
        !spool2.check_dead_man_heartbeat(),
        "heartbeat should not be due immediately after recording"
    );
}

#[test]
fn headless_render_five_lines() {
    let contract = FiveLineContract {
        what_happened: "Canary token left the machine".to_string(),
        who: "claude-code 2.1.4 (user install)".to_string(),
        r#where: "api.canary.example".to_string(),
        why: "AI-CAN-001 · evidence 2".to_string(),
        do_next: "rotate_anthropic_key".to_string(),
    };

    let rendered = render_five_lines(&contract);
    assert!(rendered.contains("Canary token left the machine"));
    assert!(rendered.contains("claude-code 2.1.4"));
    assert!(rendered.contains("api.canary.example"));
    assert!(rendered.contains("AI-CAN-001"));
    assert!(rendered.contains("rotate_anthropic_key"));

    // Should have 5 lines
    let lines: Vec<&str> = rendered.lines().collect();
    assert_eq!(lines.len(), 5, "should render exactly 5 lines");
}

#[test]
fn headless_sink_rendering() {
    let envelope = make_synthetic_critical();

    // Test Slack rendering
    let slack = SlackSink::new("https://hooks.slack.com/test");
    let slack_payload = slack.render(&envelope);
    assert!(!slack_payload.is_empty());
    assert!(slack_payload.contains("blocks"));

    // Test Telegram rendering
    let telegram = TelegramSink::new("bot_token", "chat_id");
    let telegram_payload = telegram.render(&envelope);
    assert!(!telegram_payload.is_empty());

    // Test Webhook rendering
    let webhook = WebhookSink::new("https://example.com/webhook");
    let webhook_payload = webhook.render(&envelope);
    assert!(!webhook_payload.is_empty());
    assert!(webhook_payload.contains("headless-test-001"));
}

#[test]
fn headless_template_rendering() {
    let envelope = make_synthetic_critical();
    let template = "Alert: {{title}} from {{agent_family}} at {{subject_value}}";
    let rendered = render_template(template, &envelope);
    assert!(rendered.contains("Headless test alert"));
    assert!(rendered.contains("claude-code"));
    assert!(rendered.contains("api.example.com"));
}

#[test]
fn headless_hmac_signing() {
    let secret = "test-secret";
    let timestamp = "1234567890";
    let body = "{\"test\": true}";
    let sig = hmac_sign(secret, timestamp, body);
    assert!(!sig.is_empty());

    let headers = hmac_headers(secret, timestamp, body);
    assert_eq!(headers.len(), 2);
    assert!(headers[0].0.contains("Timestamp"));
    assert!(headers[1].0.contains("Signature"));
    assert!(headers[1].1.starts_with("sha256="));
}

#[test]
fn headless_retry_ladder_5xx() {
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000, 5_000, 30_000, 120_000, 600_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    let envelope = make_synthetic_critical();
    spool.enqueue(envelope).expect("should enqueue");

    let ladder = [1_000u64, 5_000, 30_000, 120_000, 600_000];

    for (attempt, expected_backoff) in ladder.iter().enumerate() {
        assert_eq!(
            spool.entries[0].attempts, attempt as u32,
            "attempts before failure"
        );
        assert_eq!(
            spool.remaining_retries(0),
            ladder.len() - attempt,
            "remaining retries"
        );

        // Record a 5xx/timeout failure (retryable)
        spool.record_failure(0, 0, DeliveryStatus::Retryable);

        assert_eq!(
            spool.entries[0].attempts,
            (attempt + 1) as u32,
            "attempts after failure"
        );
        assert_eq!(
            spool.entries[0].next_retry_mono, *expected_backoff,
            "next_retry_mono should be mono + backoff"
        );
        assert!(!spool.is_parked(0), "should not be parked yet");
    }

    // 6th failure (after 5 retries exhausted) should park the entry
    spool.record_failure(0, 0, DeliveryStatus::Retryable);
    assert_eq!(spool.entries[0].attempts, 6);
    assert!(
        spool.is_parked(0),
        "should be parked after 5 retries exhausted"
    );
    assert_eq!(spool.remaining_retries(0), 0, "no remaining retries");
}

#[test]
fn headless_retry_ladder_4xx_misconfigured() {
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000, 5_000, 30_000, 120_000, 600_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    let envelope = make_synthetic_critical();
    spool.enqueue(envelope).expect("should enqueue");

    // Report 4xx failure — automatically marks as misconfigured, no retry
    spool.record_failure(0, 0, DeliveryStatus::Misconfigured);

    assert!(spool.is_parked(0), "should be parked after 4xx");
    assert_eq!(spool.remaining_retries(0), 0, "no remaining retries");
    assert_eq!(spool.entries[0].attempts, 1);
    assert_eq!(spool.entries[0].next_retry_mono, 0, "no retry scheduled");
}

#[test]
fn headless_spool_cap_drops_oldest_low_medium() {
    // Small cap to force dropping
    let spool_config = SpoolConfig {
        max_total_bytes: 200, // very small cap
        retry_ladder: vec![1_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    // Enqueue a low-severity entry
    let mut low_env = make_synthetic_critical();
    low_env.severity = Severity::Low;
    low_env.alert_id = "low-001".to_string();
    spool.enqueue(low_env).expect("should enqueue low");

    // Enqueue a medium-severity entry
    let mut med_env = make_synthetic_critical();
    med_env.severity = Severity::Medium;
    med_env.alert_id = "med-001".to_string();
    spool.enqueue(med_env).expect("should enqueue medium");

    // Now enqueue a critical — should drop oldest low/medium to make room
    let mut crit_env = make_synthetic_critical();
    crit_env.severity = Severity::Critical;
    crit_env.alert_id = "crit-001".to_string();
    let result = spool.enqueue(crit_env);
    assert!(result.is_ok(), "critical should be enqueued");

    // The critical should be present
    let has_critical = spool
        .entries
        .iter()
        .any(|e| e.envelope.severity == Severity::Critical);
    assert!(has_critical, "critical should be in spool");

    // At least one low/medium should have been dropped
    let low_med_count = spool
        .entries
        .iter()
        .filter(|e| matches!(e.envelope.severity, Severity::Low | Severity::Medium))
        .count();
    // We had 2 low/medium, cap is tiny, so at most 1 should remain (or 0)
    assert!(low_med_count <= 1, "oldest low/medium should be dropped");
}

#[test]
fn headless_spool_cap_never_drops_critical() {
    let spool_config = SpoolConfig {
        max_total_bytes: 100, // tiny cap
        retry_ladder: vec![1_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    // Enqueue two criticals (both will exceed cap, but neither is dropped)
    let mut crit1 = make_synthetic_critical();
    crit1.severity = Severity::Critical;
    crit1.alert_id = "crit-001".to_string();
    spool.enqueue(crit1).expect("first critical");

    let mut crit2 = make_synthetic_critical();
    crit2.severity = Severity::Critical;
    crit2.alert_id = "crit-002".to_string();
    spool.enqueue(crit2).expect("second critical");

    // Both criticals should be present
    let crit_count = spool
        .entries
        .iter()
        .filter(|e| e.envelope.severity == Severity::Critical)
        .count();
    assert_eq!(crit_count, 2, "both criticals should be retained");

    // delivery_incomplete should be set
    assert!(
        spool.delivery_incomplete,
        "delivery_incomplete should be set"
    );
}

#[test]
fn headless_spool_cap_rejects_noncritical_when_full() {
    let spool_config = SpoolConfig {
        max_total_bytes: 100, // tiny cap
        retry_ladder: vec![1_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let mut spool = BoundedSpool::new(spool_config);

    // Fill spool with a critical (over cap, but critical is kept)
    let mut crit = make_synthetic_critical();
    crit.severity = Severity::Critical;
    crit.alert_id = "crit-001".to_string();
    spool.enqueue(crit).expect("critical enqueued");

    // Now try to enqueue a non-critical (low) — should be rejected since no room
    // and no low/medium to drop (only critical present)
    let mut low = make_synthetic_critical();
    low.severity = Severity::Low;
    low.alert_id = "low-001".to_string();
    let result = spool.enqueue(low);
    assert!(
        result.is_err(),
        "non-critical should be rejected when cap full"
    );
}

/// An alert for a specific rule, at a severity that is not exempt from cooldown.
fn make_alert(rule_id: &str, alert_id: &str) -> AlertEnvelope {
    let mut envelope = make_synthetic_critical();
    envelope.alert_id = alert_id.to_string();
    envelope.rule.id = rule_id.to_string();
    envelope.severity = Severity::High;
    envelope.tier = "D3".to_string();
    envelope
}

/// A manager where cooldown is the only thing that can hold an alert back.
fn manager_with_cooldown() -> DeliveryManager {
    let spool_config = SpoolConfig {
        max_total_bytes: 10_000_000,
        retry_ladder: vec![1_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    };
    let config = DeliveryConfig {
        cooldown_mono: 60_000,
        digest_window_mono: None,
        quiet_hours: None,
    };
    DeliveryManager::new(BoundedSpool::new(spool_config), config)
}

/// Positive: rule A cooling down must not block rule B waiting behind it.
#[test]
fn headless_cooldown_is_per_rule() {
    let mut delivery = manager_with_cooldown();
    delivery
        .spool
        .enqueue(make_alert("AI-EXF-001", "a-1"))
        .expect("enqueue A");

    let first = delivery.try_deliver(1_000, None).expect("A delivers first");
    assert_eq!(first.envelope.rule.id, "AI-EXF-001");
    let idx = delivery.spool.index_of("a-1").expect("A is still spooled");
    delivery.spool.record_success(idx);

    // A fires again inside its cooldown, then B arrives. A is first in the spool.
    delivery
        .spool
        .enqueue(make_alert("AI-EXF-001", "a-2"))
        .expect("enqueue A again");
    delivery
        .spool
        .enqueue(make_alert("AI-EXF-002", "b-1"))
        .expect("enqueue B");

    let next = delivery
        .try_deliver(2_000, None)
        .expect("B must deliver while A cools down");
    assert_eq!(
        next.envelope.rule.id, "AI-EXF-002",
        "another rule's cooldown must not block B"
    );
    let idx = delivery.spool.index_of("b-1").expect("B is still spooled");
    delivery.spool.record_success(idx);

    assert!(
        delivery.try_deliver(2_000, None).is_none(),
        "only the cooling A is left, and it stays blocked"
    );
}

/// Negative: the rule that set the cooldown is still held back, and released when it expires.
#[test]
fn headless_cooldown_blocks_the_same_rule() {
    let mut delivery = manager_with_cooldown();
    delivery
        .spool
        .enqueue(make_alert("AI-EXF-001", "a-1"))
        .expect("enqueue A");
    assert!(delivery.try_deliver(1_000, None).is_some());
    let idx = delivery.spool.index_of("a-1").expect("A is still spooled");
    delivery.spool.record_success(idx);

    delivery
        .spool
        .enqueue(make_alert("AI-EXF-001", "a-2"))
        .expect("enqueue A again");
    assert!(
        delivery.try_deliver(2_000, None).is_none(),
        "the same rule inside its cooldown is blocked"
    );
    assert!(
        delivery.try_deliver(1_000 + 60_000, None).is_some(),
        "the alert is delivered once the cooldown elapses"
    );
}

/// T-121: a subject with a quote, a backslash and control characters must still produce valid
/// JSON — the payload is built as a value, not formatted into a JSON string.
#[test]
fn headless_slack_payload_escapes_the_subject() {
    let sink = SlackSink::new("https://hooks.slack.com/test");
    let mut envelope = make_synthetic_critical();
    let subject = "he said \"hi\" \\ line";
    envelope.subject.value = subject.to_string();

    let payload = sink.payload(&envelope);
    let section = payload["blocks"][1]["text"]["text"]
        .as_str()
        .expect("section text");
    assert!(
        section.contains(subject),
        "the subject survives intact: {section}"
    );
    assert_eq!(payload["blocks"][0]["type"], "header");
    assert_eq!(payload["blocks"][2]["elements"][0]["type"], "mrkdwn");

    let rendered = sink.render(&envelope);
    assert!(
        !rendered.contains(subject),
        "the raw subject must not appear unescaped in the JSON: {rendered}"
    );

    // Control characters are escaped by the serializer too.
    envelope.subject.value = "tab\there\u{7}".to_string();
    let payload = sink.payload(&envelope);
    let section = payload["blocks"][1]["text"]["text"]
        .as_str()
        .expect("section text");
    assert!(
        section.contains("tab\there\u{7}"),
        "control characters are preserved in the value"
    );
    assert!(
        !sink.render(&envelope).contains('\u{7}'),
        "a raw control character must not reach the payload"
    );
}

/// T-122 positive: a multi-line value is folded into its own line, so the contract stays five
/// lines instead of growing a sixth.
#[test]
fn headless_five_lines_fold_multiline_values() {
    let contract = FiveLineContract {
        what_happened: "relay endpoint changed\nsecond line".to_string(),
        who: "claude-code\r\n2.1.4".to_string(),
        r#where: "api.example.com".to_string(),
        why: "AI-REL-001".to_string(),
        do_next: "rotate_key\n".to_string(),
    };
    let rendered = render_five_lines(&contract);
    assert_eq!(
        rendered.lines().count(),
        5,
        "the contract is five lines: {rendered:?}"
    );
    assert!(
        rendered.contains("relay endpoint changed \u{23ce} second line"),
        "the break is folded, not dropped: {rendered}"
    );
    assert!(rendered.contains("claude-code \u{23ce} 2.1.4"));
    assert!(rendered.contains("rotate_key \u{23ce}"));
}

/// T-122 negative: an ordinary value renders exactly as before.
#[test]
fn headless_five_lines_leave_ordinary_values_alone() {
    let contract = FiveLineContract {
        what_happened: "relay endpoint changed".to_string(),
        who: "claude-code 2.1.4".to_string(),
        r#where: "api.example.com".to_string(),
        why: "AI-REL-001".to_string(),
        do_next: "rotate_key".to_string(),
    };
    assert_eq!(
        render_five_lines(&contract),
        "relay endpoint changed\nclaude-code 2.1.4\napi.example.com\nAI-REL-001\nrotate_key"
    );
}

/// The sink bodies use the same folding: a multi-line subject cannot add lines to Slack's four
/// body lines or to Telegram's message.
#[test]
fn headless_sink_bodies_keep_their_line_count() {
    let mut envelope = make_synthetic_critical();
    envelope.subject.value = "relay.example\nsee also: other.example".to_string();
    envelope.title = "Endpoint moved\nand again".to_string();

    let slack = SlackSink::new("https://hooks.slack.com/test").payload(&envelope);
    let section = slack["blocks"][1]["text"]["text"]
        .as_str()
        .expect("section text");
    assert_eq!(
        section.lines().count(),
        4,
        "Slack keeps who/where/why/next: {section:?}"
    );
    assert!(section.contains("relay.example \u{23ce} see also: other.example"));

    let telegram = TelegramSink::new("token", "chat").render(&envelope);
    assert!(
        !telegram.contains("relay.example\nsee also"),
        "the subject must not start a new line: {telegram:?}"
    );
    assert!(telegram.contains("relay.example \u{23ce} see also: other.example"));
}
