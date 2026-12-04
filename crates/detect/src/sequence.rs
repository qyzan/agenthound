//! Sequence correlator for detection-spec §3.3.
//!
//! Stateful matching of ordered event sequences (on: sequence rules).
//! Tracks progress through steps per group_by key, within a time window.

use std::collections::HashMap;

use crate::parser::{ParsedRule, SequenceStep};
use serde_yaml::Value;

/// State for a single sequence rule instance within one group key.
#[derive(Debug, Clone)]
struct SeqState {
    /// Number of non-absent steps matched so far
    required_matched: usize,
    /// Total non-absent steps in the rule
    total_required: usize,
    /// Timestamp (mono) of the first matched step
    first_ts: u64,
    /// Whether the rule has already fired in this window
    fired: bool,
    /// Whether an absent step occurred during this window
    absent_occurred: bool,
    /// Whether the sequence has started (first step matched)
    started: bool,
    /// Occurrences counted per non-absent step index, for repeating steps
    repeats: HashMap<usize, u32>,
    /// Ids of the events this sequence has matched so far, in order
    evidence: Vec<String>,
}

impl SeqState {
    fn new(total_required: usize) -> Self {
        Self {
            required_matched: 0,
            total_required,
            first_ts: 0,
            fired: false,
            absent_occurred: false,
            started: false,
            repeats: HashMap::new(),
            evidence: Vec::new(),
        }
    }

    /// Count one occurrence of step `index`; true once it reaches `threshold`.
    fn occurrence(&mut self, index: usize, threshold: u32) -> bool {
        let count = self.repeats.entry(index).or_insert(0);
        *count += 1;
        *count >= threshold
    }

    fn reset(&mut self) {
        self.required_matched = 0;
        self.first_ts = 0;
        self.fired = false;
        self.absent_occurred = false;
        self.started = false;
        self.repeats.clear();
        self.evidence.clear();
    }
}

/// A stateful sequence matcher that tracks events and fires sequence rules.
pub struct SequenceMatcher {
    rules: Vec<ParsedRule>,
    /// State per (rule_id, group_key)
    state: HashMap<(String, String), SeqState>,
}

impl SequenceMatcher {
    /// Create a new sequence matcher with the given rules.
    pub fn new(rules: Vec<ParsedRule>) -> Self {
        let rules: Vec<ParsedRule> = rules.into_iter().filter(|r| r.on == "sequence").collect();
        Self {
            rules,
            state: HashMap::new(),
        }
    }

    /// Feed an event to the matcher. Returns rule ids that fired as a result.
    pub fn feed(&mut self, event: &Value) -> Vec<String> {
        self.feed_detailed(event)
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// Feed an event, returning each fired rule with the ids of the events it matched.
    pub fn feed_detailed(&mut self, event: &Value) -> Vec<(String, Vec<String>)> {
        let ts = event.get("mono").and_then(|v| v.as_u64()).unwrap_or(0);
        let mut fired: Vec<(String, Vec<String>)> = Vec::new();

        for rule in &self.rules {
            let steps = match &rule.steps {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };

            let total_required = steps.iter().filter(|s| !s.absent).count();

            let group_by = rule.group_by.as_deref().unwrap_or("");
            let group_key = if group_by.is_empty() {
                String::new()
            } else {
                event
                    .get(group_by)
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };

            let within = rule.within.unwrap_or(u64::MAX);

            let state_key = (rule.id.clone(), group_key.clone());
            let state = self
                .state
                .entry(state_key)
                .or_insert_with(|| SeqState::new(total_required));

            // If already fired, check if window expired for re-arming
            if state.fired {
                if ts.saturating_sub(state.first_ts) > within {
                    state.reset();
                } else {
                    continue;
                }
            }

            // Check absent steps: if event matches an absent step, mark it
            for step in steps {
                if step.absent && step_matches(step, event) {
                    state.absent_occurred = true;
                }
            }

            // Not started yet
            if !state.started {
                // Check if event matches the first non-absent step
                let first_non_absent = steps.iter().find(|s| !s.absent);
                if let Some(first_step) = first_non_absent
                    && step_matches(first_step, event)
                {
                    state.started = true;
                    state.first_ts = ts;
                    record_evidence(state, event);
                    // A repeating first step counts its own occurrences, so a rule whose
                    // only step repeats can still reach its threshold.
                    if first_step.repeat == 0 || state.occurrence(0, first_step.repeat) {
                        state.required_matched = 1;
                    }
                }
                // Check if complete (only if no absent steps to wait for)
                let has_absent = steps.iter().any(|s| s.absent);
                if !has_absent
                    && state.started
                    && state.required_matched >= state.total_required
                    && !state.absent_occurred
                {
                    state.fired = true;
                    fired.push((rule.id.clone(), state.evidence.clone()));
                }
                continue;
            }

            // Active sequence — check window expiry
            if ts.saturating_sub(state.first_ts) > within {
                // Window closed. Fire if complete.
                if state.required_matched >= state.total_required && !state.absent_occurred {
                    state.fired = true;
                    fired.push((rule.id.clone(), state.evidence.clone()));
                }
                // Reset and try to start new sequence with this event
                state.reset();
                let first_non_absent = steps.iter().find(|s| !s.absent);
                if let Some(first_step) = first_non_absent
                    && step_matches(first_step, event)
                {
                    state.started = true;
                    state.first_ts = ts;
                    record_evidence(state, event);
                    // A repeating first step counts its own occurrences, so a rule whose
                    // only step repeats can still reach its threshold.
                    if first_step.repeat == 0 || state.occurrence(0, first_step.repeat) {
                        state.required_matched = 1;
                    }
                }
                // Check absent for this event
                for step in steps {
                    if step.absent && step_matches(step, event) {
                        state.absent_occurred = true;
                    }
                }
                if state.started
                    && state.required_matched >= state.total_required
                    && !state.absent_occurred
                {
                    state.fired = true;
                    fired.push((rule.id.clone(), state.evidence.clone()));
                }
                continue;
            }

            // Active within window — try to advance
            if state.required_matched < state.total_required {
                // Find the next non-absent step to match
                // We need to match steps in order, skipping absent ones
                let non_absent_steps: Vec<&SequenceStep> =
                    steps.iter().filter(|s| !s.absent).collect();

                if state.required_matched < non_absent_steps.len() {
                    let index = state.required_matched;
                    let next_step = non_absent_steps[index];
                    if step_matches(next_step, event) {
                        // Accumulate occurrences; advance only once the step's count is met.
                        if next_step.repeat == 0 || state.occurrence(index, next_step.repeat) {
                            state.required_matched += 1;
                            record_evidence(state, event);
                        }
                    } else {
                        // Check if event matches a later non-absent step (skip)
                        for (i, step) in non_absent_steps
                            .iter()
                            .enumerate()
                            .skip(state.required_matched + 1)
                        {
                            if step_matches(step, event) {
                                state.required_matched = i + 1;
                                record_evidence(state, event);
                                break;
                            }
                        }
                    }
                }
            }

            // Check if complete (only if no absent steps to wait for)
            let has_absent = steps.iter().any(|s| s.absent);
            if !has_absent
                && state.started
                && state.required_matched >= state.total_required
                && !state.absent_occurred
                && !state.fired
            {
                state.fired = true;
                fired.push((rule.id.clone(), state.evidence.clone()));
            }
        }

        fired
    }

    /// Reset all state (e.g., for testing).
    pub fn reset(&mut self) {
        self.state.clear();
    }

    /// Finish processing: evaluate any sequences that should fire because
    /// the window has effectively closed (no more events). Returns fired rule ids.
    pub fn finish(&mut self) -> Vec<String> {
        let mut fired = Vec::new();
        for rule in &self.rules {
            let total_required = rule
                .steps
                .as_ref()
                .map(|s| s.iter().filter(|st| !st.absent).count())
                .unwrap_or(0);
            let keys: Vec<(String, String)> = self
                .state
                .keys()
                .filter(|(rid, _)| rid == &rule.id)
                .cloned()
                .collect();
            for key in keys {
                if let Some(state) = self.state.get_mut(&key) {
                    if state.fired {
                        continue;
                    }
                    if state.required_matched >= total_required && !state.absent_occurred {
                        state.fired = true;
                        fired.push(rule.id.clone());
                    }
                }
            }
        }
        fired
    }
}

/// Remember the event an advanced step consumed, so the finding can cite it.
fn record_evidence(state: &mut SeqState, event: &Value) {
    if let Some(id) = event.get("id").and_then(Value::as_str)
        && !state.evidence.iter().any(|seen| seen == id)
    {
        state.evidence.push(id.to_string());
    }
}

/// Check if an event matches a sequence step.
fn step_matches(step: &SequenceStep, event: &Value) -> bool {
    let event_kind = event.get("kind").and_then(|v| v.as_str()).unwrap_or("");

    // Check kind
    if event_kind != step.kind {
        return false;
    }

    // Check where clause
    if let Some(wc) = &step.where_clause {
        crate::parser::evaluate_match_clause(wc, event)
    } else {
        true
    }
}

/// Evaluate a parsed sequence rule against a sequence of events.
/// Returns true if the sequence was satisfied.
pub fn evaluate_sequence(rule: &ParsedRule, events: &[Value]) -> bool {
    let mut matcher = SequenceMatcher::new(vec![rule.clone()]);
    for event in events {
        let fired = matcher.feed(event);
        if !fired.is_empty() {
            return true;
        }
    }
    !matcher.finish().is_empty()
}
