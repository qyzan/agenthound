//! Event matcher for detection-spec §3.1 grammar.
//!
//! Matches events against parsed rules using the predicate system.

use crate::parser::ParsedRule;
use serde_yaml::Value;

/// Result of matching a rule against an event.
#[derive(Debug, Clone)]
pub struct MatchResult {
    /// Whether the rule matched
    pub matched: bool,
    /// The rule that was matched
    pub rule_id: String,
}

/// Match a parsed rule against an event.
///
/// Returns `true` if the rule matches the event.
pub fn match_rule(rule: &ParsedRule, event: &Value) -> bool {
    crate::parser::evaluate_rule(rule, event)
}

/// Match a parsed rule against an event, returning detailed result.
pub fn match_rule_detailed(rule: &ParsedRule, event: &Value) -> MatchResult {
    MatchResult {
        matched: match_rule(rule, event),
        rule_id: rule.id.clone(),
    }
}

/// Evaluate multiple rules against an event.
pub fn match_rules(rules: &[ParsedRule], event: &Value) -> Vec<MatchResult> {
    rules
        .iter()
        .map(|r| match_rule_detailed(r, event))
        .collect()
}

/// Filter rules that match a given event.
pub fn matching_rules<'a>(rules: &'a [ParsedRule], event: &Value) -> Vec<&'a ParsedRule> {
    rules.iter().filter(|r| match_rule(r, event)).collect()
}
