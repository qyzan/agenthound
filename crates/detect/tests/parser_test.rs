//! Tests for the rule parser (T-030).

use detect::parser::{
    RuleParseError, canary_label, evaluate_rule, evaluate_rule_with_canary, parse_rule,
};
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
    assert_eq!(
        rule.within,
        Some(120_000_000_000),
        "within is parsed into nanoseconds, the unit mono carries"
    );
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

/// An event from `field: value` pairs, where a dotted field becomes one level of nesting.
fn event_with(fields: &[(&str, &str)]) -> Value {
    let mut map = serde_yaml::Mapping::new();
    for (key, value) in fields {
        match key.split_once('.') {
            Some((outer, inner)) => {
                let mut nested = serde_yaml::Mapping::new();
                nested.insert((*inner).into(), Value::String((*value).into()));
                map.insert((*outer).into(), Value::Mapping(nested));
            }
            None => {
                map.insert((*key).into(), Value::String((*value).into()));
            }
        }
    }
    Value::Mapping(map)
}

const CANARY_RULE: &str = "id: TEST-030\ntitle: Canary left the machine\ntier: D1\nseverity: critical\non: event\nmatch:\n  kind: net.connect\n  dst.sni: { canary_label: true }\nscore: 100\n";

/// Positive: a registered marker as an SNI label, a DNS label or a URL host label is the canary
/// label — §3.5's "a DNS label or an SNI hostname component".
#[test]
fn canary_label_matches_a_registered_marker() {
    let markers = vec!["m4rk3r7c1e".to_string()];
    let rule = parse_rule(CANARY_RULE).expect("a canary rule must parse");

    let sni = event_with(&[
        ("kind", "net.connect"),
        ("dst.sni", "tls.m4rk3r7c1e.t.example"),
    ]);
    assert!(
        evaluate_rule_with_canary(&rule, &sni, &markers),
        "a registered marker in the SNI must match"
    );
    assert_eq!(
        canary_label(&rule, &sni, &markers).as_deref(),
        Some("m4rk3r7c1e"),
        "the verdict must carry the label that held the marker"
    );

    let dns_rule = "id: TEST-031\ntitle: Canary DNS\ntier: D1\nseverity: critical\non: event\nmatch:\n  kind: dns.query\n  name: { canary_label: true }\nscore: 100\n";
    let dns = parse_rule(dns_rule).expect("a DNS canary rule must parse");
    let query = event_with(&[("kind", "dns.query"), ("name", "m4rk3r7c1e.exfil.example")]);
    assert!(evaluate_rule_with_canary(&dns, &query, &markers));
    assert_eq!(
        canary_label(&dns, &query, &markers).as_deref(),
        Some("m4rk3r7c1e")
    );

    let url_rule = "id: TEST-032\ntitle: Canary URL\ntier: D2\nseverity: high\non: event\nmatch:\n  kind: hook.tool_use\n  urls: { canary_label: true }\nscore: 85\n";
    let url = parse_rule(url_rule).expect("a URL canary rule must parse");
    let tool_use = event_with(&[
        ("kind", "hook.tool_use"),
        ("urls", "https://m4rk3r7c1e.exfil.example/collect?x=1"),
    ]);
    assert!(evaluate_rule_with_canary(&url, &tool_use, &markers));
    assert_eq!(
        canary_label(&url, &tool_use, &markers).as_deref(),
        Some("m4rk3r7c1e"),
        "a URL's host labels count, not its path"
    );
}

/// Negative: without a registered marker there is no canary and no label — a lookalike label, an
/// empty registry or a rule without the predicate must not invent one.
#[test]
fn canary_label_is_absent_without_a_registered_marker() {
    let rule = parse_rule(CANARY_RULE).expect("a canary rule must parse");
    let markers = vec!["m4rk3r7c1e".to_string()];
    let event = event_with(&[
        ("kind", "net.connect"),
        ("dst.sni", "tls.m4rk3r7c1e.t.example"),
    ]);

    let other_registry = vec!["0thermarker".to_string()];
    assert!(!evaluate_rule_with_canary(&rule, &event, &other_registry));
    assert_eq!(canary_label(&rule, &event, &other_registry), None);

    let lookalike = event_with(&[
        ("kind", "net.connect"),
        ("dst.sni", "tls.m4rk3r7c1e0.t.example"),
    ]);
    assert!(
        !evaluate_rule_with_canary(&rule, &lookalike, &markers),
        "a marker inside a longer label is not a label of its own"
    );
    assert_eq!(canary_label(&rule, &lookalike, &markers), None);

    assert!(
        !evaluate_rule(&rule, &event),
        "with no registry nothing is a canary (§3.5: the registry is local)"
    );
    assert_eq!(canary_label(&rule, &event, &[]), None);

    let plain_rule = "id: TEST-033\ntitle: No canary\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: net.connect\nscore: 50\n";
    let plain = parse_rule(plain_rule).expect("a plain rule must parse");
    assert_eq!(
        canary_label(&plain, &event, &markers),
        None,
        "a rule without canary_label cannot carry a canary label"
    );
}

/// `within` is normalised once, at load, into the unit events carry (ns).
#[test]
fn parser_parses_within_into_nanoseconds() {
    let rule = |within: &str| {
        let yaml = format!(
            "id: TEST-040\ntitle: Window\ntier: D3\nseverity: high\non: sequence\nsteps:\n  - kind: file.read\nwithin: {within}\ngroup_by: session\nscore: 60\n"
        );
        parse_rule(&yaml)
    };

    assert_eq!(rule("120s").unwrap().within, Some(120_000_000_000));
    assert_eq!(rule("500ms").unwrap().within, Some(500_000_000));
    assert_eq!(rule("5m").unwrap().within, Some(300_000_000_000));
    assert_eq!(rule("2h").unwrap().within, Some(7_200_000_000_000));
    assert_eq!(
        rule("120").unwrap().within,
        Some(120_000_000_000),
        "a bare integer is seconds, as it was before the unit was fixed"
    );

    let err = rule("\"soon\"").expect_err("an unparsable window must not parse");
    assert!(
        matches!(&err, RuleParseError::InvalidField { field, .. } if field == "within"),
        "expected a typed InvalidField for within, got {err:?}"
    );
}

/// Positive: an `any_of` list still parses into alternative branches and constrains the rule.
#[test]
fn parser_accepts_a_list_any_of() {
    let yaml = "id: TEST-023\ntitle: List any_of\ntier: D2\nseverity: high\non: event\nmatch:\n  kind: config.change\n  any_of:\n    - file: \"~/.claude/settings.json\"\n    - file: \"~/.codex/config.toml\"\nscore: 40\n";
    let rule = parse_rule(yaml).expect("a list any_of must parse");
    let clause = rule.match_clause.as_ref().expect("match clause");
    assert_eq!(
        clause.alternatives.len(),
        2,
        "each list item is one alternative branch"
    );

    let event = |file: &str| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("kind".into(), Value::String("config.change".into()));
        map.insert("file".into(), Value::String(file.into()));
        Value::Mapping(map)
    };
    assert!(evaluate_rule(&rule, &event("~/.claude/settings.json")));
    assert!(evaluate_rule(&rule, &event("~/.codex/config.toml")));
    assert!(
        !evaluate_rule(&rule, &event("~/.cursor/mcp.json")),
        "a parsed list must still constrain the rule"
    );
}

/// Negative: a non-list `any_of` is a typed error naming the clause and its line — skipping it
/// would leave a clause with no alternatives, which matches every event.
#[test]
fn parser_rejects_non_list_any_of() {
    let yaml = "id: TEST-024\ntitle: String any_of\ntier: D2\nseverity: high\non: event\nmatch:\n  kind: config.change\n  any_of: not-a-list\nscore: 40\n";
    let err = parse_rule(yaml).expect_err("a non-list any_of must not parse");
    match &err {
        RuleParseError::NotASequence {
            clause,
            value,
            line: Some(line),
        } => {
            assert_eq!(clause, "any_of");
            assert_eq!(value, "\"not-a-list\"");
            assert_eq!(*line, 8, "the error must point at the any_of clause");
        }
        other => panic!("expected NotASequence with a line, got {other:?}"),
    }
    let message = err.to_string();
    assert!(
        message.contains("'any_of'")
            && message.contains("not-a-list")
            && message.contains("line 8"),
        "the message must name the clause, the value and the line: {message}"
    );
}

/// Negative: `all_of` gets the same treatment as `any_of`.
#[test]
fn parser_rejects_non_list_all_of() {
    let yaml = "id: TEST-025\ntitle: String all_of\ntier: D2\nseverity: high\non: event\nmatch:\n  kind: config.change\n  all_of: not-a-list\nscore: 40\n";
    let err = parse_rule(yaml).expect_err("a non-list all_of must not parse");
    match &err {
        RuleParseError::NotASequence {
            clause,
            value,
            line: Some(line),
        } => {
            assert_eq!(clause, "all_of");
            assert_eq!(value, "\"not-a-list\"");
            assert_eq!(*line, 8, "the error must point at the all_of clause");
        }
        other => panic!("expected NotASequence with a line, got {other:?}"),
    }
    let message = err.to_string();
    assert!(
        message.contains("'all_of'")
            && message.contains("not-a-list")
            && message.contains("line 8"),
        "the message must name the clause, the value and the line: {message}"
    );
}

/// Positive: one operator per field still parses for every operator the parser knows, and a
/// single numeric operator keeps evaluating inclusively.
#[test]
fn parser_accepts_one_operator_per_field() {
    let yaml = r#"id: TEST-026
title: One operator per field
tier: D3
severity: high
on: event
match:
  kind: file.read
  bytes: { gt: 10 }
  bytes_out: { gte: 10 }
  count: { lt: 10 }
  length: { lte: 10 }
  path: { startswith: "~/.ssh" }
  body: { matches: "PRIVATE KEY" }
  class: { in: ["secret.env"] }
  name: { not_in: ["README.md"] }
  pid: { exists: true }
  dst.sni: { canary_label: true }
score: 40
"#;
    let rule = parse_rule(yaml).expect("one operator per field must parse");
    let clause = rule.match_clause.as_ref().expect("match clause");
    assert_eq!(
        clause.required.len(),
        11,
        "kind plus all ten single operators stay in the clause: {:?}",
        clause.required
    );

    let gte = "id: TEST-027\ntitle: One gte\ntier: D3\nseverity: high\non: event\nmatch:\n  bytes_out: { gte: 4096 }\nscore: 40\n";
    let rule = parse_rule(gte).expect("a single gte must parse");
    let event = |bytes: u64| {
        let mut map = serde_yaml::Mapping::new();
        map.insert("bytes_out".into(), Value::Number(bytes.into()));
        Value::Mapping(map)
    };
    assert!(evaluate_rule(&rule, &event(4096)), "gte is inclusive");
    assert!(!evaluate_rule(&rule, &event(4095)));
}

/// Negative: two operators on one field is a typed error naming the field and both operators —
/// keeping the first one silently made the rule wider than it was written.
#[test]
fn parser_rejects_two_operators_on_one_field() {
    let yaml = "id: TEST-028\ntitle: Two operators\ntier: D3\nseverity: high\non: event\nmatch:\n  score: { gte: 50, lt: 90 }\nscore: 40\n";
    let err = parse_rule(yaml).expect_err("two operators on one field must not parse");
    match &err {
        RuleParseError::InvalidField {
            field,
            value,
            expected,
        } => {
            assert_eq!(field, "score");
            assert!(
                value.contains("gte") && value.contains("lt"),
                "the error must name both operators, got {value}"
            );
            assert_eq!(expected, "one operator per field");
        }
        other => panic!("expected InvalidField, got {other:?}"),
    }
    let message = err.to_string();
    assert!(
        message.contains("'score'")
            && message.contains("gte")
            && message.contains("lt")
            && message.contains("one operator per field"),
        "the message must name the field and both operators: {message}"
    );
}
