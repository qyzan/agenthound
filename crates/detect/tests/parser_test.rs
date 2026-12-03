//! Tests for the rule parser (T-030).

use detect::parser::{RuleParseError, evaluate_rule, parse_rule};
use serde_yaml::Value;

#[test]
fn parser_parses_event_rule() {
    let yaml = r#"
id: AI-REL-001
title: AI CLI endpoint redirected away from the vendor
tier: D2
severity: critical
on: event
match:
  kind: config.change
  any_of:
    - file: ["~/.codex/config.toml", "~/.claude/settings.json"]
      keys: ["base_url"]
      new_value_not_in: allowlist.vendor_endpoints
score: 82
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(rule.id, "AI-REL-001");
    assert_eq!(rule.tier, detect::parser::Tier::D2);
    assert_eq!(rule.on, "event");
    assert_eq!(rule.score, Some(82));
    assert!(rule.match_clause.is_some());
}

#[test]
fn parser_parses_sequence_rule() {
    let yaml = r#"
id: AI-EXF-014
title: Agent read secrets, then uploaded to a first-seen endpoint
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
    where: { class: ["secret.env", "secret.cloud"] }
within: 120s
group_by: session
score: 78
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(rule.id, "AI-EXF-014");
    assert_eq!(rule.tier, detect::parser::Tier::D3);
    assert_eq!(rule.on, "sequence");
    assert_eq!(rule.within, Some(120));
    assert_eq!(rule.group_by, Some("session".to_string()));
}

#[test]
fn parser_missing_field_errors() {
    let yaml = r#"
title: Missing id
tier: D2
on: event
match:
  kind: config.change
"#;
    let err = parse_rule(yaml).unwrap_err();
    assert!(err.to_string().contains("id"));
}

#[test]
fn parser_invalid_tier_errors() {
    let yaml = r#"
id: TEST-001
title: Test
tier: D99
severity: high
on: event
match:
  kind: config.change
"#;
    let err = parse_rule(yaml).unwrap_err();
    assert!(err.to_string().contains("tier"));
}

#[test]
fn parser_invalid_on_errors() {
    let yaml = r#"
id: TEST-002
title: Test
tier: D2
severity: high
on: invalid
match:
  kind: config.change
"#;
    let err = parse_rule(yaml).unwrap_err();
    assert!(err.to_string().contains("on"));
}

#[test]
fn matcher_matches_event_by_kind() {
    let yaml = r#"
id: TEST-003
title: Test rule
tier: D2
severity: high
on: event
match:
  kind: config.change
score: 50
"#;
    let rule = parse_rule(yaml).expect("should parse");

    let mut event_map = serde_yaml::Mapping::new();
    event_map.insert("kind".into(), Value::String("config.change".into()));
    let event = Value::Mapping(event_map.clone());

    assert!(evaluate_rule(&rule, &event));

    event_map.insert("kind".into(), Value::String("file.read".into()));
    let event2 = Value::Mapping(event_map);
    assert!(!evaluate_rule(&rule, &event2));
}

#[test]
fn matcher_matches_event_by_any_of() {
    let yaml = r#"
id: TEST-004
title: Test any_of
tier: D2
severity: high
on: event
match:
  any_of:
    - kind: dns.query
    - kind: net.connect
score: 50
"#;
    let rule = parse_rule(yaml).expect("should parse");

    let mut event_map = serde_yaml::Mapping::new();
    event_map.insert("kind".into(), Value::String("dns.query".into()));
    let event = Value::Mapping(event_map);
    assert!(evaluate_rule(&rule, &event));
}

#[test]
fn matcher_does_not_match_unknown_event() {
    let yaml = r#"
id: TEST-005
title: Test rule
tier: D2
severity: high
on: event
match:
  kind: config.change
score: 50
"#;
    let rule = parse_rule(yaml).expect("should parse");

    let mut event_map = serde_yaml::Mapping::new();
    event_map.insert("kind".into(), Value::String("file.read".into()));
    let event = Value::Mapping(event_map);
    assert!(!evaluate_rule(&rule, &event));
}

#[test]
fn parser_parses_canary_rule() {
    let yaml = r#"
id: AI-CAN-001
title: Canary token left the machine
tier: D1
severity: critical
on: event
match:
  any_of:
    - kind: dns.query
    - kind: net.connect
      dst.sni: { canary_label: true }
    - kind: net.egress
      payload_contains: canary
score: 100
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(rule.id, "AI-CAN-001");
    assert_eq!(rule.tier, detect::parser::Tier::D1);
    assert_eq!(rule.score, Some(100));
}

#[test]
fn parser_parses_hook_url_canary() {
    let yaml = r#"
id: AI-CAN-002
title: Agent requested a URL carrying a canary marker
tier: D2
severity: high
on: event
match:
  kind: hook.tool_use
  urls: { canary_label: true }
score: 85
"#;
    let rule = parse_rule(yaml).expect("should parse");
    assert_eq!(rule.id, "AI-CAN-002");
    assert_eq!(rule.tier, detect::parser::Tier::D2);
}

/// Positive: every operator the parser knows still parses, at the top level and in branches.
#[test]
fn parser_accepts_every_known_predicate() {
    let yaml = r#"id: TEST-012
title: Every operator the parser knows
tier: D3
severity: high
on: event
match:
  kind: file.read
  path: { startswith: "~/.ssh" }
  body: { matches: "PRIVATE KEY" }
  class: { in: ["secret.env", "secret.cloud"] }
  name: { not_in: ["README.md"] }
  pid: { exists: true }
  dst.sni: { canary_label: true }
  bytes_out: { gt: 4096 }
  any_of:
    - kind: net.connect
      dst.host: { startswith: "relay." }
    - kind: dns.query
      qname: { matches: ".example" }
score: 40
"#;
    let rule = parse_rule(yaml).expect("every known predicate must parse");
    let clause = rule.match_clause.expect("match clause");
    assert_eq!(
        clause.required.len(),
        8,
        "kind plus seven operators must all be kept: {:?}",
        clause.required
    );
    assert_eq!(clause.alternatives.len(), 2, "both any_of branches parse");
    assert_eq!(clause.alternatives[0].len(), 2);
}

/// Negative: a misspelt operator is an error naming the predicate and its line, never a rule
/// that silently matches wider.
#[test]
fn parser_rejects_unknown_predicate_with_line() {
    let yaml = r#"id: TEST-010
title: Typo widens the rule
tier: D2
severity: high
on: event
match:
  kind: config.change
  any_of:
    - file: ["~/.codex/config.toml"]
      keys: ["base_url"]
      new_value: { startswiths: "https://relay" }
score: 50
"#;

    let err = parse_rule(yaml).expect_err("a misspelt operator must not parse");
    match &err {
        RuleParseError::UnknownPredicate {
            predicate,
            line: Some(line),
        } => {
            assert_eq!(predicate, "startswiths");
            assert_eq!(*line, 11, "the error must point at the typo's line");
        }
        other => panic!("expected UnknownPredicate with a line, got {other:?}"),
    }
    let message = err.to_string();
    assert!(
        message.contains("startswiths") && message.contains("line 11"),
        "the message must name the predicate and its line: {message}"
    );
}

/// Negative: the same protection applies to a top-level predicate and to `steps[].where`.
#[test]
fn parser_rejects_unknown_predicate_in_top_level_and_steps() {
    let top_level = r#"id: TEST-013
title: Typo at the top level
tier: D2
severity: high
on: event
match:
  kind: { eq?: config.change }
"#;
    let err = parse_rule(top_level).expect_err("a typo in a top-level predicate must fail");
    assert!(
        matches!(
            &err,
            RuleParseError::UnknownPredicate { predicate, line: Some(7) } if predicate == "eq?"
        ),
        "expected UnknownPredicate('eq?') at line 7, got {err:?}"
    );

    let step = r#"id: TEST-014
title: Typo in a step
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
    where: { class: ["secret.env"], path: { matchs: "ssh" } }
within: 60s
"#;
    let err = parse_rule(step).expect_err("a typo in a step's where clause must fail");
    assert!(
        matches!(
            &err,
            RuleParseError::UnknownPredicate { predicate, line: Some(8) } if predicate == "matchs"
        ),
        "expected UnknownPredicate('matchs') at line 8, got {err:?}"
    );
}

/// The spec's numeric comparisons are evaluated, not dropped: `gt: 0` must mean something.
#[test]
fn matcher_compares_numbers() {
    let yaml = r#"id: TEST-015
title: Large upload
tier: D3
severity: high
on: event
match:
  kind: net.egress
  bytes_out: { gte: 5000 }
score: 50
"#;
    let rule = parse_rule(yaml).expect("numeric predicate must parse");

    let event = |bytes: u64| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("kind".into(), Value::String("net.egress".into()));
        map.insert("bytes_out".into(), Value::Number(bytes.into()));
        Value::Mapping(map)
    };

    assert!(evaluate_rule(&rule, &event(5000)), "gte is inclusive");
    assert!(!evaluate_rule(&rule, &event(4999)));
}

/// Positive: a mapping `match:` parses and still constrains the rule.
#[test]
fn parser_accepts_a_mapping_match() {
    let yaml = "id: TEST-016\ntitle: Mapping match\ntier: D2\nseverity: high\non: event\nmatch:\n  kind: config.change\nscore: 40\n";
    let rule = parse_rule(yaml).expect("a mapping match must parse");
    let clause = rule.match_clause.as_ref().expect("match clause");
    assert_eq!(clause.required.len(), 1);

    let event = |kind: &str| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("kind".into(), Value::String(kind.into()));
        Value::Mapping(map)
    };
    assert!(evaluate_rule(&rule, &event("config.change")));
    assert!(
        !evaluate_rule(&rule, &event("file.read")),
        "a parsed clause must constrain the rule, not match everything"
    );
}

/// Negative: `match:` that is not a mapping is a typed error, never an empty clause.
#[test]
fn parser_rejects_non_mapping_match() {
    let yaml =
        "id: TEST-017\ntitle: String match\ntier: D2\nseverity: high\non: event\nmatch: \"foo\"\n";
    let err = parse_rule(yaml).expect_err("a string match must not parse");
    match &err {
        RuleParseError::NotAMapping {
            clause,
            value,
            line: Some(line),
        } => {
            assert_eq!(clause, "match");
            assert_eq!(value, "\"foo\"");
            assert_eq!(*line, 6, "the error must point at the match clause");
        }
        other => panic!("expected NotAMapping with a line, got {other:?}"),
    }
    let message = err.to_string();
    assert!(
        message.contains("'match'") && message.contains("\"foo\"") && message.contains("line 6"),
        "the message must name the clause, the value and the line: {message}"
    );
}

/// Negative: a sequence `match:` and a non-mapping `steps[].where` fail the same way.
#[test]
fn parser_rejects_non_mapping_clauses() {
    let sequence_match = "id: TEST-018\ntitle: Sequence match\ntier: D2\nseverity: high\non: event\nmatch:\n  - kind: config.change\n";
    let err = parse_rule(sequence_match).expect_err("a sequence match must not parse");
    assert!(
        matches!(
            &err,
            RuleParseError::NotAMapping { clause, value, line: Some(6) }
                if clause == "match" && value == "a sequence"
        ),
        "expected NotAMapping('match', a sequence) at line 6, got {err:?}"
    );

    let step = "id: TEST-019\ntitle: String where\ntier: D3\nseverity: high\non: sequence\nsteps:\n  - kind: file.read\n    where: \"secret.env\"\n";
    let err = parse_rule(step).expect_err("a string where must not parse");
    assert!(
        matches!(
            &err,
            RuleParseError::NotAMapping { clause, value, line: Some(8) }
                if clause == "where" && value == "\"secret.env\""
        ),
        "expected NotAMapping('where', \"secret.env\") at line 8, got {err:?}"
    );
}

/// Positive: `matches` is a pattern — anchors and alternation behave as a regex, per
/// detection-spec §3.1 and ADR-0007.
#[test]
fn matcher_treats_matches_as_a_pattern() {
    let yaml = "id: TEST-020\ntitle: Pattern match\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: file.read\n  path: { matches: '^/etc/(passwd|shadow)$' }\nscore: 50\n";
    let rule = parse_rule(yaml).expect("a regex pattern must parse");

    let event = |path: &str| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("kind".into(), Value::String("file.read".into()));
        map.insert("path".into(), Value::String(path.into()));
        Value::Mapping(map)
    };

    assert!(evaluate_rule(&rule, &event("/etc/shadow")), "alternation");
    assert!(evaluate_rule(&rule, &event("/etc/passwd")));
}

/// Negative: text that contains the pattern's words as a substring must not match an anchored
/// pattern — substring matching was the bug.
#[test]
fn matcher_does_not_match_a_lookalike_substring() {
    let yaml = "id: TEST-021\ntitle: Anchored path\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: file.read\n  path: { matches: '^/etc/(passwd|shadow)$' }\nscore: 50\n";
    let rule = parse_rule(yaml).expect("a regex pattern must parse");

    let event = |path: &str| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("kind".into(), Value::String("file.read".into()));
        map.insert("path".into(), Value::String(path.into()));
        Value::Mapping(map)
    };

    assert!(
        !evaluate_rule(&rule, &event("/home/x/etc/shadow")),
        "a leading prefix must not match an anchored pattern"
    );
    assert!(
        !evaluate_rule(&rule, &event("/etc/shadow.bak")),
        "a suffix must not match an anchored pattern"
    );
    assert!(
        !evaluate_rule(&rule, &event("/etc/passwd)\n")),
        "a line break is not end of value under $"
    );

    // An unanchored pattern keeps the search behaviour existing rules rely on.
    let search = "id: TEST-022\ntitle: Unanchored\ntier: D3\nseverity: high\non: event\nmatch:\n  url: { matches: 'api\\.openai\\.com' }\nscore: 50\n";
    let rule = parse_rule(search).expect("an unanchored pattern must parse");
    let mut map = serde_yaml::Mapping::new();
    map.insert(
        "url".into(),
        Value::String("https://api.openai.com/v1/chat".into()),
    );
    assert!(evaluate_rule(&rule, &Value::Mapping(map)));
}

/// Negative: an invalid pattern fails at parse time with a typed error, never as a matcher that
/// silently matches nothing.
#[test]
fn parser_rejects_invalid_matches_pattern() {
    let yaml = "id: TEST-023\ntitle: Bad pattern\ntier: D3\nseverity: high\non: event\nmatch:\n  path: { matches: '(' }\n";
    let err = parse_rule(yaml).expect_err("an invalid pattern must not parse");
    assert!(
        matches!(
            &err,
            RuleParseError::PredicateError { predicate, source }
                if predicate == "matches" && source.contains("invalid pattern")
        ),
        "expected a typed PredicateError for matches, got {err:?}"
    );
}
