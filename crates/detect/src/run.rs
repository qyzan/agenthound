//! The detection entry point: a rule set and an event stream in, findings out.
//!
//! Event rules (`on: event`) are evaluated per event; sequence rules (`on: sequence`) are fed to
//! the stateful matcher in order (`detection-spec.md` §3.2–§3.3). One finding per rule per stream
//! is enough here: merging and dedupe across sessions belong to the alert layer (§6).

use serde_yaml::Value;

use crate::parser::{ParsedRule, evaluate_match_clause};
use crate::sequence::SequenceMatcher;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub title: String,
    pub tier: String,
    pub severity: String,
    pub score: i64,
}

impl Finding {
    fn of(rule: &ParsedRule) -> Self {
        Self {
            rule: rule.id.clone(),
            title: rule.title.clone(),
            tier: rule.tier.to_string(),
            severity: rule.severity.clone(),
            score: rule.score.unwrap_or(0),
        }
    }
}

/// Run every rule over the events, in stream order, and return the findings it produced.
pub fn run(rules: &[ParsedRule], events: &[Value]) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut matched: Vec<String> = Vec::new();
    let event_rules: Vec<&ParsedRule> = rules.iter().filter(|rule| rule.on == "event").collect();
    let mut sequence = SequenceMatcher::new(rules.to_vec());

    for event in events {
        for rule in &event_rules {
            let fires = rule
                .match_clause
                .as_ref()
                .is_some_and(|clause| evaluate_match_clause(clause, event));
            if fires {
                record(&mut findings, &mut matched, rule);
            }
        }
        for id in sequence.feed(event) {
            if let Some(rule) = rules.iter().find(|rule| rule.id == id) {
                record(&mut findings, &mut matched, rule);
            }
        }
    }

    // A rule that fired on an earlier event is still reported once: the stream is one session.
    findings
}

fn record(findings: &mut Vec<Finding>, matched: &mut Vec<String>, rule: &ParsedRule) {
    if matched.iter().any(|id| id == &rule.id) {
        return;
    }
    matched.push(rule.id.clone());
    findings.push(Finding::of(rule));
}
