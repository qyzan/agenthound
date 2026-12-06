//! Tests for verdict merge, episode materialisation, and dedupe (detection-spec §2/§6).
//! Verify with: cargo test -p detect verdict_

use detect::verdict::*;
use serde_yaml::Value;

/// Episode creation and basic properties.
#[test]
fn verdict_episode_basic() {
    let mut ep = Episode::new("session-1", 1000);
    ep.end_mono = 2000;
    assert_eq!(ep.session_id, "session-1");
    assert_eq!(ep.start_mono, 1000);
    assert_eq!(ep.end_mono, 2000);
    assert_eq!(ep.duration(), 1000);
}

/// Episode overlap detection.
#[test]
fn verdict_episode_overlap() {
    let mut a = Episode::new("s1", 1000);
    a.end_mono = 2000;
    let mut b = Episode::new("s2", 1500);
    b.end_mono = 2500;
    let mut c = Episode::new("s3", 3000);
    c.end_mono = 4000;

    assert!(a.overlaps(&b));
    assert!(!a.overlaps(&c));
    assert!(!b.overlaps(&c));
}

/// Materialise episodes from events.
#[test]
fn verdict_materialise_episodes() {
    let events = vec![
        serde_yaml::to_value(serde_yaml::Mapping::from_iter([
            ("kind".into(), Value::String("file.read".into())),
            ("class".into(), Value::String("secret.env".into())),
            ("mono".into(), Value::Number(1000u64.into())),
        ]))
        .unwrap(),
        serde_yaml::to_value(serde_yaml::Mapping::from_iter([
            ("kind".into(), Value::String("net.egress".into())),
            ("bytes".into(), Value::Number(4096u64.into())),
            ("mono".into(), Value::Number(2000u64.into())),
        ]))
        .unwrap(),
    ];

    let episodes = materialise_episodes("session-1", &events);
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0].reads, vec!["secret.env"]);
    assert_eq!(episodes[0].egress.len(), 1);
    assert_eq!(episodes[0].egress[0].bytes, 4096);
}

/// Episodes split on idle > 90s.
#[test]
fn verdict_materialise_episodes_idle_split() {
    let events = vec![
        serde_yaml::to_value(serde_yaml::Mapping::from_iter([
            ("kind".into(), Value::String("file.read".into())),
            ("mono".into(), Value::Number(1000u64.into())),
        ]))
        .unwrap(),
        serde_yaml::to_value(serde_yaml::Mapping::from_iter([
            ("kind".into(), Value::String("file.read".into())),
            (
                "mono".into(),
                Value::Number((1000u64 + 91_000_000_000u64).into()),
            ),
        ]))
        .unwrap(),
    ];

    let episodes = materialise_episodes("session-1", &events);
    assert_eq!(episodes.len(), 2);
}

/// Dedupe key equality.
#[test]
fn verdict_dedupe_key_eq() {
    use detect::scoring::DedupeKey;
    let a = DedupeKey::new("AI-REL-001", "session-1", vec!["dst.sni".to_string()]);
    let b = DedupeKey::new("AI-REL-001", "session-1", vec!["dst.sni".to_string()]);
    let c = DedupeKey::new("AI-REL-002", "session-1", vec!["dst.sni".to_string()]);
    assert_eq!(a, b);
    assert_ne!(a, c);
}

/// Verdict construction.
#[test]
fn verdict_construction() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let key = DedupeKey::new("AI-REL-001", "session-1", vec![]);
    let v = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key,
        1000,
    );
    assert_eq!(v.rule_id, "AI-REL-001");
    assert_eq!(v.score, 82);
    assert!(v.evidence_ids.is_empty());
}

/// Verdict merge: overlapping episodes combine evidence.
#[test]
fn verdict_merge_overlapping() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let key1 = DedupeKey::new("AI-REL-001", "session-1", vec![]);
    let key2 = DedupeKey::new("AI-EXF-014", "session-1", vec![]);

    let mut v1 = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key1,
        1000,
    );
    v1.evidence_ids.push("ev-1".to_string());
    v1.episode_id = Some("ep-1".to_string());

    let mut v2 = Verdict::new(
        "AI-EXF-014",
        70,
        Confidence::Likely,
        Presentation::High,
        key2,
        1500,
    );
    v2.evidence_ids.push("ev-2".to_string());
    v2.episode_id = Some("ep-1".to_string());

    let merged = merge_verdicts(&[v1, v2]);
    // Should merge into one verdict (same episode)
    assert_eq!(merged.len(), 1);
    assert!(merged[0].evidence_ids.contains(&"ev-1".to_string()));
    assert!(merged[0].evidence_ids.contains(&"ev-2".to_string()));
    // Score should be max
    assert_eq!(merged[0].score, 82);
}

/// Verdict merge: non-overlapping verdicts stay separate.
#[test]
fn verdict_merge_separate() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let key1 = DedupeKey::new("AI-REL-001", "session-1", vec![]);
    let key2 = DedupeKey::new("AI-REL-001", "session-2", vec![]);

    let v1 = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key1,
        1000,
    );
    let v2 = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key2,
        100000,
    );

    let merged = merge_verdicts(&[v1, v2]);
    // Different sessions → should NOT merge
    assert_eq!(merged.len(), 2);
}

/// Dedupe check.
#[test]
fn verdict_is_duplicate() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let key = DedupeKey::new("AI-REL-001", "session-1", vec![]);
    let v1 = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key.clone(),
        1000,
    );
    let v2 = Verdict::new(
        "AI-REL-001",
        82,
        Confidence::Likely,
        Presentation::High,
        key,
        1000 + 100,
    );

    let existing = vec![v1];
    assert!(is_duplicate_verdict(&v2, &existing));
}

/// Empty merge.
#[test]
fn verdict_merge_empty() {
    let merged = merge_verdicts(&[]);
    assert!(merged.is_empty());
}

/// T-263: two findings with no session never merge, even when both carry the `-` placeholder
/// and fire within 90 s (detection-spec §6: a finding with no session is a card of its own).
#[test]
fn verdict_should_merge_sessionless_findings_never_merge() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let key_a = DedupeKey::new(
        "AI-CRED-002",
        "-",
        vec!["~/.claude/.credentials.json".to_string()],
    );
    let key_b = DedupeKey::new("AI-REL-001", "-", vec!["relay.example.net".to_string()]);
    let a = Verdict::new(
        "AI-CRED-002",
        82,
        Confidence::Likely,
        Presentation::Critical,
        key_a,
        1_000,
    );
    let b = Verdict::new(
        "AI-REL-001",
        90,
        Confidence::Likely,
        Presentation::Critical,
        key_b,
        2_000,
    );
    assert!(
        !should_merge(&a, &b),
        "two sessionless findings must not merge"
    );
    assert_eq!(merge_verdicts(&[a, b]).len(), 2);

    // An empty session is no session too.
    let key_c = DedupeKey::new("AI-CRED-002", "", vec![]);
    let key_d = DedupeKey::new("AI-REL-001", "", vec![]);
    let c = Verdict::new(
        "AI-CRED-002",
        82,
        Confidence::Likely,
        Presentation::Critical,
        key_c,
        1_000,
    );
    let d = Verdict::new(
        "AI-REL-001",
        90,
        Confidence::Likely,
        Presentation::Critical,
        key_d,
        2_000,
    );
    assert!(!should_merge(&c, &d));
}

/// T-263: the same real session within 90 s still merges; the same session past 90 s does not,
/// and a sessionless finding never joins a session's card.
#[test]
fn verdict_should_merge_same_real_session_within_90s_only() {
    use detect::scoring::{Confidence, DedupeKey, Presentation};
    let mk = |rule: &str, session: &str, mono: u64| {
        Verdict::new(
            rule,
            70,
            Confidence::Likely,
            Presentation::High,
            DedupeKey::new(rule, session, vec![]),
            mono,
        )
    };
    let read = mk("AI-EXF-014", "4242", 1_000_000_000_000);
    let relay = mk("AI-REL-001", "4242", 1_000_000_000_000 + 20_000_000_000);
    assert!(
        should_merge(&read, &relay),
        "same session, 20 s apart, merges"
    );

    let late = mk("AI-REL-001", "4242", 1_000_000_000_000 + 95_000_000_000);
    assert!(
        !should_merge(&read, &late),
        "same session, 95 s apart, is another episode"
    );

    let stranger = mk("AI-REL-001", "-", 1_000_000_000_000 + 20_000_000_000);
    assert!(
        !should_merge(&read, &stranger),
        "a sessionless finding never joins a session"
    );
}
