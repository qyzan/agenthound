//! Tests for baseline profiles and learn mode (detection-spec §5).
//! Verify with: cargo test -p detect baseline_

use detect::{baseline::*, parser::Tier};

/// Baseline profile: new, observe, is_ready.
#[test]
fn baseline_profile_new_and_observe() {
    let mut profile = BaselineProfile::new();
    assert!(!profile.is_ready());
    assert_eq!(profile.event_count, 0);

    profile.observe_event(Some("secret.env"), Some(8192), Some("api.anthropic.com"));
    profile.observe_event(Some("secret.key"), Some(2048), Some("api.openai.com"));
    assert!(!profile.is_ready()); // not enough events yet (need 50 or 7 days)

    assert_eq!(profile.event_count, 2);
    assert!(profile.secret_classes_seen.contains("secret.env"));
    assert!(profile.secret_classes_seen.contains("secret.key"));
    assert!(profile.endpoints.contains("api.anthropic.com"));
    assert!(profile.endpoints.contains("api.openai.com"));
}

/// Baseline profile: typical egress range.
#[test]
fn baseline_typical_egress_range() {
    let mut profile = BaselineProfile::new();
    profile.observe_event(Some("secret.env"), Some(1024), Some("api.anthropic.com"));
    profile.observe_event(Some("secret.key"), Some(2048), Some("api.openai.com"));
    profile.observe_event(Some("secret.env"), Some(4096), Some("api.anthropic.com"));

    let range = profile.typical_egress_range();
    assert!(range.is_some());
    let (p25, p75) = range.unwrap();
    assert!(p25 <= p75);
    assert!(p25 >= 1024);
    assert!(p75 <= 4096);
}

/// Baseline profile: known endpoint check.
#[test]
fn baseline_known_endpoint() {
    let mut profile = BaselineProfile::new();
    profile.observe_event(Some("secret.env"), None, Some("api.anthropic.com"));
    assert!(profile.is_known_endpoint("api.anthropic.com"));
    assert!(!profile.is_known_endpoint("evil.example.com"));
}

/// Baseline profile: typical secret check.
#[test]
fn baseline_typical_secret() {
    let mut profile = BaselineProfile::new();
    profile.observe_event(Some("secret.env"), None, None);
    assert!(profile.is_typical_secret("secret.env"));
    assert!(!profile.is_typical_secret("agent.transcript"));
}

/// Learn engine: new, observe, profile_for, should_suppress D3.
#[test]
fn learn_engine_new_and_observe() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );

    let profile = engine.profiles.get("claude-code");
    assert!(profile.is_some());
    let p = profile.unwrap();
    assert_eq!(p.event_count, 1);
    assert!(p.secret_classes_seen.contains("secret.env"));
    assert!(p.endpoints.contains("api.anthropic.com"));
}

/// Learn engine: should_suppress D3 within baseline.
#[test]
fn learn_engine_suppress_d3_within_baseline() {
    let mut engine = LearnEngine::new();
    // Populate baseline
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    engine.observe(
        "claude-code",
        Some("secret.key"),
        Some(1024),
        Some("api.openai.com"),
    );

    // D3 finding with typical secret + known endpoint should be suppressed
    let (suppressed, reason) = engine.should_suppress(
        "claude-code",
        &Tier::D3,
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert!(
        suppressed,
        "D3 finding within baseline should be suppressed"
    );
    assert!(!reason.is_empty(), "reason should explain why suppressed");
}

/// Learn engine: should_suppress D3 outside baseline.
#[test]
fn learn_engine_not_suppress_d3_outside_baseline() {
    let engine = LearnEngine::new();
    // No baseline populated yet
    let (suppressed, _reason) = engine.should_suppress(
        "claude-code",
        &Tier::D3,
        Some("secret.env"),
        Some(5000),
        Some("unknown.com"),
    );
    assert!(
        !suppressed,
        "D3 finding with unknown endpoint should not be suppressed when no baseline"
    );
}

/// Learn engine: should_suppress D2 never suppressed.
#[test]
fn learn_engine_never_suppress_d2() {
    let mut engine = LearnEngine::new();
    // Populate baseline anyway
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );

    let (suppressed, _reason) = engine.should_suppress(
        "claude-code",
        &Tier::D2,
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert!(
        !suppressed,
        "D2 finding should never be suppressed, even within baseline"
    );
}

/// Learn engine: should_suppress D1 never suppressed.
#[test]
fn learn_engine_never_suppress_d1() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );

    let (suppressed, _reason) = engine.should_suppress(
        "claude-code",
        &Tier::D1,
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert!(!suppressed, "D1 finding should never be suppressed");
}

/// Learn engine: baseline ready check.
#[test]
fn learn_engine_baseline_ready() {
    let mut engine = LearnEngine::new();
    // Populate baseline enough events to be ready (50 events, or 7 days)
    // We'll test with 50 events
    for _ in 0..50 {
        engine.observe(
            "claude-code",
            Some("secret.env"),
            Some(2048),
            Some("api.anthropic.com"),
        );
    }
    let ready = engine.check_baseline_ready("claude-code");
    assert!(ready, "baseline should be ready after 50 events");
}

/// Learn engine: baseline not ready with few events.
#[test]
fn learn_engine_baseline_not_ready_yet() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    let ready = engine.check_baseline_ready("claude-code");
    assert!(!ready, "baseline should not be ready with just 1 event");
}

/// Learn engine: reset on new install.
#[test]
fn learn_engine_reset() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert_eq!(engine.profiles.get("claude-code").unwrap().event_count, 1);

    engine.reset();
    assert_eq!(
        engine.profiles.get("claude-code").map(|p| p.event_count),
        None
    );
    assert!(engine.learn_elapsed().as_secs() < 2);
}

/// Learn engine: never suppresses D1/D2 even in learn mode.
#[test]
fn learn_engine_never_suppress_d1_d2_in_learn_mode() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );

    let (d1_suppressed, _d1_reason) = engine.should_suppress(
        "claude-code",
        &Tier::D1,
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert!(!d1_suppressed, "D1 should never be suppressed");

    let (d2_suppressed, _d2_reason) = engine.should_suppress(
        "claude-code",
        &Tier::D2,
        Some("secret.env"),
        Some(2048),
        Some("api.anthropic.com"),
    );
    assert!(!d2_suppressed, "D2 should never be suppressed");
}

/// Learn engine: typical egress range.
#[test]
fn learn_engine_typical_egress_range() {
    let mut engine = LearnEngine::new();
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(512),
        Some("api.anthropic.com"),
    );
    engine.observe(
        "claude-code",
        Some("secret.key"),
        Some(2048),
        Some("api.openai.com"),
    );
    engine.observe(
        "claude-code",
        Some("secret.env"),
        Some(1024),
        Some("api.anthropic.com"),
    );

    let profile = engine.profiles.get("claude-code").unwrap();
    let range = profile.typical_egress_range();
    assert!(range.is_some());
    let (p25, p75) = range.unwrap();
    assert!(p25 <= p75);
    assert!(p25 >= 512);
    assert!(p75 <= 2048);
}
