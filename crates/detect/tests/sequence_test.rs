//! Tests for sequence matching (T-031).

use detect::parser::parse_rule;
use detect::sequence::{SequenceMatcher, evaluate_sequence};
use serde_yaml::Value;

fn make_event(kind: &str, mono: u64, extra: &[(&str, Value)]) -> Value {
    let mut map = serde_yaml::Mapping::new();
    map.insert("kind".into(), Value::String(kind.into()));
    map.insert("mono".into(), Value::Number(mono.into()));
    for (k, v) in extra {
        map.insert((*k).into(), v.clone());
    }
    Value::Mapping(map)
}

#[test]
fn sequence_matches_in_order() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
    where: { class: ["secret.env"] }
  - kind: net.egress
    where: { bytes_out: { gt: 0 } }
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event(
            "file.read",
            100,
            &[
                ("class", Value::String("secret.env".into())),
                ("session", Value::String("s1".into())),
            ],
        ),
        make_event(
            "net.egress",
            200,
            &[
                ("bytes_out", Value::Number(5000.into())),
                ("session", Value::String("s1".into())),
            ],
        ),
    ];
    assert!(evaluate_sequence(&rule, &events));
}

#[test]
fn sequence_does_not_match_out_of_order() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
    where: { class: ["secret.env"] }
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event(
            "net.egress",
            100,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "file.read",
            200,
            &[
                ("class", Value::String("secret.env".into())),
                ("session", Value::String("s1".into())),
            ],
        ),
    ];
    assert!(!evaluate_sequence(&rule, &events));
}

#[test]
fn sequence_does_not_match_different_groups() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event("file.read", 100, &[("session", Value::String("s1".into()))]),
        make_event(
            "net.egress",
            200,
            &[("session", Value::String("s2".into()))],
        ),
    ];
    assert!(!evaluate_sequence(&rule, &events));
}

#[test]
fn sequence_within_window() {
    // `mono` is nanoseconds, so a 10 s window is 10_000_000_000.
    const SECOND: u64 = 1_000_000_000;
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 10s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    // Within window: 5 s apart.
    let events = vec![
        make_event(
            "file.read",
            SECOND,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "net.egress",
            SECOND + 5 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(evaluate_sequence(&rule, &events));

    // Outside window: 20 s apart.
    let rule2 = parse_rule(yaml).expect("should parse");
    let events2 = vec![
        make_event(
            "file.read",
            SECOND,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "net.egress",
            SECOND + 20 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(!evaluate_sequence(&rule2, &events2));
}

#[test]
fn sequence_interleaved_events_ok() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event("file.read", 100, &[("session", Value::String("s1".into()))]),
        make_event(
            "file.write",
            150,
            &[("session", Value::String("s1".into()))],
        ), // interleaved
        make_event(
            "net.egress",
            200,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(evaluate_sequence(&rule, &events));
}

#[test]
fn sequence_repeat_step() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded multiple times
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
    repeat: true
  - kind: file.write
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event("file.read", 100, &[("session", Value::String("s1".into()))]),
        make_event(
            "net.egress",
            150,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "net.egress",
            160,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "file.write",
            200,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(evaluate_sequence(&rule, &events));
}

#[test]
fn sequence_absent_step() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, no cleanup
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: file.delete
    absent: true
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    // Absent step did NOT occur → should fire
    let events = vec![make_event(
        "file.read",
        100,
        &[("session", Value::String("s1".into()))],
    )];
    assert!(evaluate_sequence(&rule, &events));

    // Absent step DID occur → should NOT fire
    let rule2 = parse_rule(yaml).expect("should parse");
    let events2 = vec![
        make_event("file.read", 100, &[("session", Value::String("s1".into()))]),
        make_event(
            "file.delete",
            150,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(!evaluate_sequence(&rule2, &events2));
}

#[test]
fn sequence_feed_returns_fired_ids() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let mut matcher = SequenceMatcher::new(vec![rule]);

    let e1 = make_event("file.read", 100, &[("session", Value::String("s1".into()))]);
    let fired1 = matcher.feed(&e1);
    assert!(fired1.is_empty());

    let e2 = make_event(
        "net.egress",
        200,
        &[("session", Value::String("s1".into()))],
    );
    let fired2 = matcher.feed(&e2);
    assert_eq!(fired2, vec!["AI-EXF-014"]);
}

/// T-117 positive: `within: 120s` is 120 seconds of `mono` (ns), so events 100 s apart are one
/// sequence — before the unit was fixed the window was 120 ns and never matched.
#[test]
fn sequence_fires_inside_120_seconds() {
    const SECOND: u64 = 1_000_000_000;
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(
        rule.within,
        Some(120 * SECOND),
        "120s must be 120 seconds of nanoseconds"
    );
    let events = vec![
        make_event(
            "file.read",
            60 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "net.egress",
            60 * SECOND + 100 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(
        evaluate_sequence(&rule, &events),
        "100 s is inside a 120 s window"
    );
}

/// T-117 negative: 121 s apart is outside the window and must not fire.
#[test]
fn sequence_does_not_fire_outside_120_seconds() {
    const SECOND: u64 = 1_000_000_000;
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
  - kind: net.egress
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    let events = vec![
        make_event(
            "file.read",
            60 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
        make_event(
            "net.egress",
            60 * SECOND + 121 * SECOND,
            &[("session", Value::String("s1".into()))],
        ),
    ];
    assert!(
        !evaluate_sequence(&rule, &events),
        "121 s is outside a 120 s window"
    );
}

const SINGLE_REPEAT: &str = r#"
id: AI-EXF-030
title: Repeated egress
tier: D3
severity: high
on: sequence
steps:
  - kind: net.egress
    repeat: 3
within: 120s
group_by: session
score: 70
"#;

fn egresses(count: u64) -> Vec<Value> {
    const SECOND: u64 = 1_000_000_000;
    (0..count)
        .map(|index| {
            make_event(
                "net.egress",
                60 * SECOND + index * 5 * SECOND,
                &[("session", Value::String("s1".into()))],
            )
        })
        .collect()
}

/// T-118 positive: a sequence whose only step repeats fires once the configured count of
/// occurrences has been seen — it used to stay at zero progress forever.
#[test]
fn sequence_single_repeat_step_fires_at_count() {
    let rule = parse_rule(SINGLE_REPEAT).expect("should parse");
    assert_eq!(
        rule.steps.as_ref().expect("steps")[0].repeat,
        3,
        "repeat: 3 is a count, not a flag"
    );

    assert!(
        evaluate_sequence(&rule, &egresses(3)),
        "three occurrences meet repeat: 3"
    );
}

/// T-118 negative: one occurrence short is not the threshold.
#[test]
fn sequence_single_repeat_step_needs_the_count() {
    let rule = parse_rule(SINGLE_REPEAT).expect("should parse");
    assert!(
        !evaluate_sequence(&rule, &egresses(2)),
        "two occurrences must not satisfy repeat: 3"
    );
}

/// `repeat: true` is the spec's shorthand: the step has to occur more than once.
#[test]
fn sequence_repeat_true_means_twice() {
    let yaml = r#"
id: AI-EXF-031
title: Repeated egress, shorthand
tier: D3
severity: high
on: sequence
steps:
  - kind: net.egress
    repeat: true
within: 120s
group_by: session
score: 70
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(rule.steps.as_ref().expect("steps")[0].repeat, 2);

    assert!(evaluate_sequence(&rule, &egresses(2)));
    assert!(!evaluate_sequence(&rule, &egresses(1)));
}
