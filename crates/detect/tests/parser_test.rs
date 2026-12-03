//! Tests for the rule parser (T-030).

use detect::parser::{evaluate_rule, parse_rule};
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
