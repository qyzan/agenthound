//! The detection entry point: a rule set and an event stream in, findings out.
//!
//! Event rules (`on: event`) are evaluated per event; sequence rules (`on: sequence`) are fed to
//! the stateful matcher in order (`detection-spec.md` §3.2–§3.3). One finding per rule per stream
//! is enough here: merging and dedupe across sessions belong to the alert layer (§6).

use serde_yaml::Value;

use crate::parser::{ParsedRule, evaluate_match_clause, parse_rule};
use crate::sequence::SequenceMatcher;

/// The rules that ship with the binary (`rules/detection/*.yaml`).
///
/// Embedded rather than read from disk: the daemon has no rule-bundle path yet
/// (`detection-spec.md` §8 step 6), so the four v0.1 rules travel with the code that ships them.
const SHIPPED_RULES: [&str; 4] = [
    include_str!("../../../rules/detection/AI-EXF-014.yaml"),
    include_str!("../../../rules/detection/AI-MCP-001.yaml"),
    include_str!("../../../rules/detection/AI-REL-001.yaml"),
    include_str!("../../../rules/detection/AI-SUP-003.yaml"),
];

/// The shipped rule set, parsed. A rule that cannot be parsed is a build defect, not a runtime
/// condition: `cargo test -p detect` parses the same text.
pub fn shipped_rules() -> Vec<ParsedRule> {
    SHIPPED_RULES
        .iter()
        .map(|text| parse_rule(text).expect("a shipped rule must parse"))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub title: String,
    pub tier: String,
    pub severity: String,
    pub score: i64,
    /// Ids of the events that made this rule fire, in stream order. The alert envelope links
    /// these so the user can audit the decision (§7).
    pub evidence: Vec<String>,
}

impl Finding {
    fn of(rule: &ParsedRule) -> Self {
        Self {
            rule: rule.id.clone(),
            title: rule.title.clone(),
            tier: rule.tier.to_string(),
            severity: rule.severity.clone(),
            score: rule.score.unwrap_or(0),
            evidence: Vec::new(),
        }
    }
}

/// Run every rule over the events, in stream order, and return the findings it produced.
pub fn run(rules: &[ParsedRule], events: &[Value]) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();
    let event_rules: Vec<&ParsedRule> = rules.iter().filter(|rule| rule.on == "event").collect();
    let mut sequence = SequenceMatcher::new(rules.to_vec());

    for event in events {
        for rule in &event_rules {
            let fires = rule
                .match_clause
                .as_ref()
                .is_some_and(|clause| evaluate_match_clause(clause, event));
            if fires {
                let evidence: Vec<String> = event_id(event).into_iter().collect();
                record(&mut findings, rule, &evidence);
            }
        }
        for (id, evidence) in sequence.feed_detailed(event) {
            if let Some(rule) = rules.iter().find(|rule| rule.id == id) {
                record(&mut findings, rule, &evidence);
            }
        }
    }

    // A rule that fired on an earlier event is still reported once: the stream is one session.
    findings
}

/// Record one firing, keeping every evidence id the rule matched.
fn record(findings: &mut Vec<Finding>, rule: &ParsedRule, evidence: &[String]) {
    if let Some(finding) = findings.iter_mut().find(|finding| finding.rule == rule.id) {
        for id in evidence {
            if !finding.evidence.contains(id) {
                finding.evidence.push(id.clone());
            }
        }
        return;
    }

    let mut finding = Finding::of(rule);
    finding.evidence = evidence.to_vec();
    findings.push(finding);
}

fn event_id(event: &Value) -> Option<String> {
    event.get("id").and_then(Value::as_str).map(str::to_string)
}
