//! Rule parser for detection-spec §3.1 grammar.
//!
//! Parses YAML rule definitions into typed Rust structs, with validation
//! and typed error reporting.

use regex::Regex;
use serde_yaml::Value;
use std::fmt;

/// Tier level for a rule (D1 through D4), ordered from most to least severe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tier {
    D1,
    D2,
    D3,
    D4,
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tier::D1 => write!(f, "D1"),
            Tier::D2 => write!(f, "D2"),
            Tier::D3 => write!(f, "D3"),
            Tier::D4 => write!(f, "D4"),
        }
    }
}

/// Rule status/origin — where the rule is defined / shippable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleStatus {
    Ships,
    Defined,
}

impl fmt::Display for RuleStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuleStatus::Ships => write!(f, "Ships"),
            RuleStatus::Defined => write!(f, "Defined"),
        }
    }
}

/// Predicate operators per detection-spec §3.1.
#[derive(Debug, Clone)]
pub enum Predicate {
    /// Exact value match: field == value
    Eq(String),
    /// String prefix match: field startswith value
    StartsWith(String),
    /// Compiled regex: the field matches the pattern (an unanchored search — anchor it with
    /// `^`/`$` to require the whole value). See ADR-0007.
    Matches(Regex),
    /// Value is in list: field in [val1, val2, ...]
    In(Vec<String>),
    /// Value is not in list: field not_in [val1, val2, ...]
    NotIn(Vec<String>),
    /// Field exists (non-null)
    Exists,
    /// Field is a number greater than the value
    Gt(f64),
    /// Field is a number less than the value
    Lt(f64),
    /// Field is a number greater than or equal to the value
    Gte(f64),
    /// Field is a number less than or equal to the value
    Lte(f64),
    /// A dot-separated label of the field's host is in the local canary registry, which the
    /// evaluator receives as marker ids (detection-spec §3.5). Without a registry nothing is a
    /// canary, so this cannot match on its own.
    CanaryLabel,
}

impl fmt::Display for Predicate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Predicate::Eq(v) => write!(f, "eq({v})"),
            Predicate::StartsWith(v) => write!(f, "startswith({v})"),
            Predicate::Matches(v) => write!(f, "matches({})", v.as_str()),
            Predicate::In(vals) => write!(f, "in({})", vals.join(", ")),
            Predicate::NotIn(vals) => write!(f, "not_in({})", vals.join(", ")),
            Predicate::Gt(v) => write!(f, "gt({v})"),
            Predicate::Lt(v) => write!(f, "lt({v})"),
            Predicate::Gte(v) => write!(f, "gte({v})"),
            Predicate::Lte(v) => write!(f, "lte({v})"),
            Predicate::Exists => write!(f, "exists"),
            Predicate::CanaryLabel => write!(f, "canary_label"),
        }
    }
}

/// A predicate condition on an event field.
#[derive(Debug, Clone)]
pub struct PredicateCondition {
    /// The predicate operator
    pub op: Predicate,
    /// The path within the event (dotted notation, resolves against event or episode)
    pub field: String,
}

impl PredicateCondition {
    /// Evaluate this condition against an event value without a canary registry.
    /// Returns true if the predicate matches; `canary_label` never does (see §3.5).
    pub fn evaluate(&self, event: &Value) -> bool {
        self.evaluate_with_canary(event, &[])
    }

    /// Evaluate this condition against an event value and the local canary markers.
    /// Returns true if the predicate matches.
    pub fn evaluate_with_canary(&self, event: &Value, markers: &[String]) -> bool {
        let value = self.resolve_field(event);

        match &self.op {
            Predicate::Eq(val) => match &value {
                Value::String(a) => a == val,
                Value::Number(a) => {
                    if let (Some(n), Ok(expected)) = (a.as_f64(), val.parse::<f64>()) {
                        (n - expected).abs() < f64::EPSILON
                    } else {
                        false
                    }
                }
                Value::Bool(a) => a.to_string() == *val,
                _ => false,
            },
            Predicate::StartsWith(prefix) => {
                if let Value::String(s) = &value {
                    s.starts_with(prefix)
                } else {
                    false
                }
            }
            Predicate::Matches(pattern) => match &value {
                Value::String(text) => pattern.is_match(text),
                _ => false,
            },
            // A scalar matches when it is in the list; an array field (`keys:`, `argv:`) matches
            // when any of its elements is, which is how a config.change names the keys it wrote.
            Predicate::In(vals) => match &value {
                Value::String(s) => vals.contains(s),
                Value::Sequence(items) => items.iter().any(|item| item_in(item, vals)),
                _ => false,
            },
            Predicate::NotIn(vals) => match &value {
                Value::String(s) => !vals.contains(s),
                Value::Sequence(items) => !items.iter().any(|item| item_in(item, vals)),
                _ => false,
            },
            Predicate::Gt(limit) => numeric(&value).is_some_and(|n| n > *limit),
            Predicate::Lt(limit) => numeric(&value).is_some_and(|n| n < *limit),
            Predicate::Gte(limit) => numeric(&value).is_some_and(|n| n >= *limit),
            Predicate::Lte(limit) => numeric(&value).is_some_and(|n| n <= *limit),
            Predicate::Exists => !value.is_null(),
            Predicate::CanaryLabel => marker_label(&value, markers).is_some(),
        }
    }

    /// Resolve a dotted field path against a serde_yaml::Value event.
    fn resolve_field(&self, event: &Value) -> Value {
        let mut current = event;

        for part in self.field.split('.') {
            match current {
                Value::Mapping(map) => {
                    current = map.get(part).unwrap_or(&Value::Null);
                }
                _ => return Value::Null,
            }
        }

        current.clone()
    }
}

/// Whether one element of an array field is named by a predicate list.
fn item_in(item: &Value, vals: &[String]) -> bool {
    match item {
        Value::String(s) => vals.contains(s),
        Value::Number(n) => vals.contains(&n.to_string()),
        Value::Bool(b) => vals.contains(&b.to_string()),
        _ => false,
    }
}

/// The registered marker among the dot-separated labels of the value's host, if any.
///
/// §3.5: `canary_label` matches "a DNS label or an SNI hostname component"; §3.6 also allows a
/// subdomain label, so every label of the host is checked. A marker that merely appears inside a
/// longer label is not a match — that would turn a substring into certainty.
fn marker_label(value: &Value, markers: &[String]) -> Option<String> {
    let Value::String(text) = value else {
        return None;
    };
    host_labels(text).into_iter().find(|label| {
        markers
            .iter()
            .any(|marker| marker.eq_ignore_ascii_case(label))
    })
}

/// The labels of the host named by a name, hostname or URL, lowercased.
fn host_labels(value: &str) -> Vec<String> {
    let after_scheme = value.split_once("://").map_or(value, |(_, rest)| rest);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let authority = authority.rsplit('@').next().unwrap_or(authority);
    let host = authority.split(':').next().unwrap_or(authority);

    host.split('.')
        .map(|label| label.trim().to_ascii_lowercase())
        .filter(|label| !label.is_empty())
        .collect()
}

/// Parse a `within` duration into nanoseconds, the unit `mono` carries.
///
/// The spec writes `within: 120s`; a bare integer is seconds (it was read that way before the
/// unit was fixed, so existing rules keep their meaning). An unparsable duration is an error —
/// silently dropping the window would let a sequence match at any distance.
fn parse_duration(value: &Value) -> Result<u64, RuleParseError> {
    let seconds = |count: u64| count.saturating_mul(1_000_000_000);

    if let Some(count) = value.as_u64() {
        return Ok(seconds(count));
    }

    let invalid = || RuleParseError::InvalidField {
        field: "within".into(),
        value: describe_value(value),
        expected: "a duration (120s, 500ms, 5m, 2h)".into(),
    };

    let text = value.as_str().ok_or_else(invalid)?.trim();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let count: u64 = text[..split].parse().map_err(|_| invalid())?;

    match text[split..].trim().to_ascii_lowercase().as_str() {
        "" | "s" => Ok(seconds(count)),
        "ms" => Ok(count.saturating_mul(1_000_000)),
        "m" => Ok(seconds(count.saturating_mul(60))),
        "h" => Ok(seconds(count.saturating_mul(3_600))),
        _ => Err(invalid()),
    }
}

/// A numeric event value, for the comparison predicates.
fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// A match clause from a rule definition (`match` or `steps` field).
///
/// Structure:
/// - `required`: top-level predicates (e.g., `kind: config.change`) that MUST all match
/// - `alternatives`: any_of/one_of branches; each branch is a Vec of predicates that MUST all match
///   within the branch, and the rule matches if at least one branch matches (OR)
/// - `all_of_branches`: all_of branches; each branch is a Vec of predicates that MUST all match
///   within the branch, and the rule matches only if ALL branches match (AND)
#[derive(Debug, Clone)]
pub struct MatchClause {
    /// Required predicates (top-level fields) that must ALL match
    pub required: Vec<PredicateCondition>,
    /// Alternative branches (any_of/one_of): each branch is a Vec of predicates that
    /// must ALL match, and the rule matches if at least one branch matches (OR)
    pub alternatives: Vec<Vec<PredicateCondition>>,
    /// All-of branches (all_of): each branch is a Vec of predicates that must ALL match,
    /// and the rule matches only if ALL branches match (AND between branches)
    pub all_of_branches: Vec<Vec<PredicateCondition>>,
}

/// Rule tier as parsed from YAML string "D1"|"D2"|"D3"|"D4".
fn parse_tier(s: &str) -> Option<Tier> {
    match s {
        "D1" => Some(Tier::D1),
        "D2" => Some(Tier::D2),
        "D3" => Some(Tier::D3),
        "D4" => Some(Tier::D4),
        _ => None,
    }
}

/// Rule `on` value as parsed from YAML string "event"|"sequence"|"schedule".
fn parse_on(s: &str) -> Option<&'static str> {
    match s {
        "event" => Some("event"),
        "sequence" => Some("sequence"),
        "schedule" => Some("schedule"),
        _ => None,
    }
}

/// A single step in a sequence rule.
#[derive(Debug, Clone)]
pub struct SequenceStep {
    /// The event kind this step matches (e.g., "file.read")
    pub kind: String,
    /// Additional predicates (from `where` clause)
    pub where_clause: Option<MatchClause>,
    /// If true, this step is a negative requirement (must NOT occur)
    pub absent: bool,
    /// Occurrences this step needs before it advances: `0` when it does not repeat, `2` for
    /// `repeat: true` (it has to occur more than once), `N` for `repeat: N`.
    pub repeat: u32,
}

/// A parsed rule structure corresponding to detection-spec §3.1:
/// `rule = id, title, tier, severity, on, [match | steps], [within], [group_by], [suppress_if], score, [why], [references]`
#[derive(Debug, Clone)]
pub struct ParsedRule {
    /// Rule identifier (e.g., "AI-REL-001")
    pub id: String,
    /// Human-readable title
    pub title: String,
    /// Tier (D1 = most severe, D4 = least)
    pub tier: Tier,
    /// Severity level (e.g., "critical", "high", "medium", "low")
    pub severity: String,
    /// Event type: "event", "sequence", or "schedule"
    pub on: &'static str,
    /// Match clause (field predicates) or steps clause (ordered event steps)
    pub match_clause: Option<MatchClause>,
    /// Ordered steps for sequence/schedule rules
    pub steps: Option<Vec<SequenceStep>>,
    /// Optional: time window in nanoseconds (the unit `mono` carries) for sequence rules.
    /// Parsed at load: `within: 120s` → `120_000_000_000`.
    pub within: Option<u64>,
    /// Optional: grouping key (e.g., "session")
    pub group_by: Option<String>,
    /// Optional: suppress_if condition path
    pub suppress_if: Option<String>,
    /// Optional: score (integer)
    pub score: Option<i64>,
    /// Optional: explanation/why text
    pub why: Option<String>,
    /// Optional: references/IDs
    pub references: Option<Vec<String>>,
}

impl ParsedRule {
    /// Parse a rule from a YAML string.
    pub fn from_yaml(yaml: &str) -> Result<Self, RuleParseError> {
        let source = Source(yaml);
        let value: Value = serde_yaml::from_str(yaml).map_err(|e| RuleParseError::YamlParse {
            source: e.to_string(),
            snippet: yaml.lines().take(5).collect::<Vec<_>>().join("\n"),
        })?;

        Self::from_value(value, &source)
    }

    /// Parse a rule from a serde_yaml Value.
    fn from_value(value: Value, source: &Source<'_>) -> Result<Self, RuleParseError> {
        // Extract required fields
        let id = value
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RuleParseError::MissingField("id".to_string()))?
            .to_string();

        let title = value
            .get("title")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RuleParseError::MissingField("title".to_string()))?
            .to_string();

        let tier_str = value
            .get("tier")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RuleParseError::MissingField("tier".into()))?;
        let tier = parse_tier(tier_str).ok_or_else(|| RuleParseError::InvalidField {
            field: "tier".into(),
            value: tier_str.to_string(),
            expected: "D1|D2|D3|D4".into(),
        })?;

        let severity = value
            .get("severity")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "unknown".into());

        let on_str = value
            .get("on")
            .and_then(|v| v.as_str())
            .ok_or_else(|| RuleParseError::MissingField("on".into()))?;
        let on = parse_on(on_str).ok_or_else(|| RuleParseError::InvalidField {
            field: "on".into(),
            value: on_str.to_string(),
            expected: "\"event\"|\"sequence\"|\"schedule\"".into(),
        })?;

        // Optional fields
        let within = match value.get("within") {
            Some(raw) => Some(parse_duration(raw)?),
            None => None,
        };

        let group_by = value
            .get("group_by")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let suppress_if = value
            .get("suppress_if")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let score = value.get("score").and_then(|v| v.as_i64());

        let why = value
            .get("why")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let references = value.get("references").and_then(|v| {
            v.as_sequence().map(|seq| {
                seq.iter()
                    .filter_map(|v| v.as_str().map(|s| s.to_string()))
                    .collect()
            })
        });

        // Parse match or steps clause
        let match_clause = if value.get("match").is_none() && value.get("steps").is_none() {
            None
        } else if let Some(match_val) = value.get("match") {
            Some(parse_match_clause(match_val, "match", source)?)
        } else {
            // steps clause (sequence/schedule)
            None
        };

        // Parse steps for sequence/schedule rules
        let steps = match value.get("steps").and_then(|v| v.as_sequence()) {
            Some(seq) => Some(parse_steps(seq, source)?),
            None => None,
        };

        Ok(Self {
            id,
            title,
            tier,
            severity,
            on,
            match_clause,
            steps,
            within,
            group_by,
            suppress_if,
            score,
            why,
            references,
        })
    }
}

/// Error type for rule parsing, with typed variants for different failure modes.
#[derive(Debug)]
pub enum RuleParseError {
    MissingField(String),
    InvalidField {
        field: String,
        value: String,
        expected: String,
    },
    YamlParse {
        source: String,
        snippet: String,
    },
    PredicateError {
        predicate: String,
        source: String,
    },
    /// A clause that must be a mapping of predicates was something else. It used to become an
    /// empty clause, which matches every event, so the rule fired on everything.
    NotAMapping {
        /// The clause name: `match`, `where`, …
        clause: String,
        /// The offending value, rendered for the message.
        value: String,
        /// 1-based line of the clause, when it could be located in the rule text.
        line: Option<usize>,
    },
    /// `any_of`/`one_of`/`all_of` that is not a sequence. Skipping it left a clause with no
    /// alternatives, which matches every event, so the rule fired on everything.
    NotASequence {
        /// The clause name: `any_of`, `one_of` or `all_of`.
        clause: String,
        /// The offending value, rendered for the message.
        value: String,
        /// 1-based line of the clause, when it could be located in the rule text.
        line: Option<usize>,
    },
    /// A predicate name the parser does not know. Reported instead of dropped: skipping it
    /// would make the rule match wider than it was written to.
    UnknownPredicate {
        predicate: String,
        /// 1-based line in the rule source, when the name could be located there.
        line: Option<usize>,
    },
}

impl fmt::Display for RuleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RuleParseError::MissingField(field) => {
                write!(f, "missing required field: {field}")
            }
            RuleParseError::InvalidField {
                field,
                value,
                expected,
            } => {
                write!(
                    f,
                    "invalid field '{field}': expected {expected}, got '{value}'"
                )
            }
            RuleParseError::YamlParse { source, .. } => {
                write!(f, "YAML parse error: {source}")
            }
            RuleParseError::PredicateError { predicate, source } => {
                write!(f, "predicate error: {predicate} — {source}")
            }
            RuleParseError::NotAMapping {
                clause,
                value,
                line,
            } => match line {
                Some(line) => write!(
                    f,
                    "'{clause}' must be a mapping of predicates, got {value} at line {line}"
                ),
                None => write!(f, "'{clause}' must be a mapping of predicates, got {value}"),
            },
            RuleParseError::UnknownPredicate { predicate, line } => match line {
                Some(line) => write!(f, "unknown predicate '{predicate}' at line {line}"),
                None => write!(f, "unknown predicate '{predicate}'"),
            },
            RuleParseError::NotASequence {
                clause,
                value,
                line,
            } => match line {
                Some(line) => write!(
                    f,
                    "'{clause}' must be a sequence of branch mappings, got {value} at line {line}"
                ),
                None => write!(
                    f,
                    "'{clause}' must be a sequence of branch mappings, got {value}"
                ),
            },
        }
    }
}

impl std::error::Error for RuleParseError {}

/// Parse a YAML rule string into a typed ParsedRule.
///
/// # Example
///
/// ```yaml
/// id: AI-REL-001
/// title: AI CLI endpoint redirected away from the vendor
/// tier: D2
/// severity: critical
/// on: event
/// match:
///   kind: config.change
///   any_of:
///     - file: ["~/.codex/config.toml", "~/.claude/settings.json"]
///       keys: ["base_url"]
///       new_value_not_in: allowlist.vendor_endpoints
/// score: 82
/// ```
pub fn parse_rule(yaml: &str) -> Result<ParsedRule, RuleParseError> {
    ParsedRule::from_yaml(yaml)
}

/// Evaluate a parsed rule against an event value.
///
/// # Example
///
/// ```yaml
/// id: AI-REL-001
/// on: event
/// match:
///   kind: config.change
/// ```
pub fn evaluate_rule(rule: &ParsedRule, event: &Value) -> bool {
    evaluate_rule_with_canary(rule, event, &[])
}

/// Evaluate a rule against an event and the local canary markers.
pub fn evaluate_rule_with_canary(rule: &ParsedRule, event: &Value, markers: &[String]) -> bool {
    // If the rule is "on: event", match against the event's match clause
    if rule.on == "event" {
        if let Some(match_clause) = &rule.match_clause {
            evaluate_match_clause_with_canary(match_clause, event, markers)
        } else {
            false
        }
    } else {
        false
    }
}

/// The canary label this rule sees in `event`: the host label of a `canary_label` field that is a
/// registered marker (detection-spec §3.5). `None` when the rule has no such predicate or the
/// value carries no registered marker.
///
/// The label is what an alert can print ("the name that carried the marker"), while the marker
/// itself never leaves the registry ([ADR-0002]).
pub fn canary_label(rule: &ParsedRule, event: &Value, markers: &[String]) -> Option<String> {
    let clause = rule.match_clause.as_ref()?;
    let conditions = clause
        .required
        .iter()
        .chain(clause.alternatives.iter().flatten())
        .chain(clause.all_of_branches.iter().flatten());

    for condition in conditions {
        if !matches!(condition.op, Predicate::CanaryLabel) {
            continue;
        }
        if let Some(label) = marker_label(&condition.resolve_field(event), markers) {
            return Some(label);
        }
    }
    None
}

/// Evaluate a match clause against an event, without a canary registry.
pub fn evaluate_match_clause(clause: &MatchClause, event: &Value) -> bool {
    evaluate_match_clause_with_canary(clause, event, &[])
}

/// Evaluate a match clause against an event and the local canary markers.
pub fn evaluate_match_clause_with_canary(
    clause: &MatchClause,
    event: &Value,
    markers: &[String],
) -> bool {
    // Required predicates must ALL match
    let required_ok = clause
        .required
        .iter()
        .all(|p| p.evaluate_with_canary(event, markers));

    // any_of/one_of: at least one branch must match (OR between branches)
    let any_ok = if clause.alternatives.is_empty() {
        true
    } else {
        clause.alternatives.iter().any(|branch| {
            branch
                .iter()
                .all(|p| p.evaluate_with_canary(event, markers))
        })
    };

    // all_of: ALL branches must match (AND between branches)
    let all_ok = if clause.all_of_branches.is_empty() {
        true
    } else {
        clause.all_of_branches.iter().all(|branch| {
            branch
                .iter()
                .all(|p| p.evaluate_with_canary(event, markers))
        })
    };

    required_ok && any_ok && all_ok
}

impl MatchClause {
    /// Parse a match clause from a serde_yaml::Value, without rule text: the same parse as
    /// `from_yaml`, but an unknown predicate can only be named, not located.
    pub fn from_value(val: &Value) -> Result<Self, RuleParseError> {
        parse_match_clause(val, "match", &Source(""))
    }
}

/// Render a clause value for an error message.
fn describe_value(value: &Value) -> String {
    match value {
        Value::String(text) => format!("\"{text}\""),
        Value::Sequence(_) => "a sequence".to_string(),
        Value::Null => "null".to_string(),
        Value::Mapping(_) => "a mapping".to_string(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::Tagged(tagged) => describe_value(&tagged.value),
    }
}

/// The raw rule text, used to locate a predicate name so its error can name the line.
///
/// `serde_yaml::Value` carries no spans, so this scans the text for a mapping key with that
/// name and reports the first match — the first typo is the one worth fixing.
struct Source<'a>(&'a str);

impl Source<'_> {
    /// 1-based line of `predicate` as a mapping key, if it appears in the text.
    fn line_of(&self, predicate: &str) -> Option<usize> {
        let key = format!("{predicate}:");
        self.0
            .lines()
            .position(|line| line_has_key(line, &key))
            .map(|index| index + 1)
    }

    /// The typed error for a predicate the parser does not know.
    fn unknown(&self, predicate: &str) -> RuleParseError {
        RuleParseError::UnknownPredicate {
            predicate: predicate.to_string(),
            line: self.line_of(predicate),
        }
    }
}

/// Whether `line` contains `key` at the start of an entry, after `- `, `{`, `,` or whitespace.
fn line_has_key(line: &str, key: &str) -> bool {
    let mut rest = line;
    while let Some(position) = rest.find(key) {
        let before = rest[..position].chars().next_back();
        let boundary = before.is_none_or(|c| c.is_whitespace() || c == '{' || c == ',' || c == '-');
        if boundary {
            return true;
        }
        rest = &rest[position + key.len()..];
    }
    false
}

/// Parse a YAML sequence of branch mappings into a list of predicate-branch groups.
/// Each item in the sequence is a mapping whose fields are ANDed together.
fn parse_branches(
    seq: &serde_yaml::Sequence,
    source: &Source<'_>,
) -> Result<Vec<Vec<PredicateCondition>>, RuleParseError> {
    let mut branches = Vec::new();
    for item in seq {
        if let Some(map) = item.as_mapping() {
            let mut branch_conditions = Vec::new();
            for (k, v) in map {
                if let Some(k_str) = k.as_str() {
                    branch_conditions.push(parse_single_predicate(k_str, v, source)?);
                }
            }
            if !branch_conditions.is_empty() {
                branches.push(branch_conditions);
            }
        }
    }
    Ok(branches)
}

/// Parse a step's `repeat`: absent/`false` → 0, `true` → 2, `N` → N occurrences.
fn parse_repeat(value: Option<&Value>) -> Result<u32, RuleParseError> {
    match value {
        None | Some(Value::Bool(false)) => Ok(0),
        Some(Value::Bool(true)) => Ok(2),
        Some(Value::Number(number)) => {
            Ok(number.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32)
        }
        Some(other) => Err(RuleParseError::InvalidField {
            field: "repeat".into(),
            value: describe_value(other),
            expected: "true or a count (2, 3, …)".into(),
        }),
    }
}

/// Parse the `steps` sequence of a sequence/schedule rule, propagating a bad `where` clause.
fn parse_steps(
    seq: &serde_yaml::Sequence,
    source: &Source<'_>,
) -> Result<Vec<SequenceStep>, RuleParseError> {
    let mut steps = Vec::new();
    for item in seq {
        let Some(map) = item.as_mapping() else {
            continue;
        };
        let Some(kind) = map.get("kind").and_then(|v| v.as_str()) else {
            continue;
        };
        let where_clause = match map.get("where") {
            Some(where_value) => Some(parse_match_clause(where_value, "where", source)?),
            None => None,
        };
        steps.push(SequenceStep {
            kind: kind.to_string(),
            where_clause,
            absent: map.get("absent").and_then(|v| v.as_bool()).unwrap_or(false),
            repeat: parse_repeat(map.get("repeat"))?,
        });
    }
    Ok(steps)
}

/// Parse a match clause from a serde_yaml::Value.
///
/// The clause has to be a mapping: an empty clause matches every event, so anything else is an
/// error rather than a rule that fires on everything.
fn parse_match_clause(
    val: &Value,
    clause: &str,
    source: &Source<'_>,
) -> Result<MatchClause, RuleParseError> {
    let Some(map) = val.as_mapping() else {
        return Err(RuleParseError::NotAMapping {
            clause: clause.to_string(),
            value: describe_value(val),
            line: source.line_of(clause),
        });
    };

    let mut required = Vec::new();
    let mut alternatives = Vec::new(); // Vec of Vec of PredCondition (any_of/one_of branches)
    let mut all_of_branches = Vec::new(); // Vec of Vec of PredCondition (all_of branches)

    {
        for (key, value) in map {
            let key_str = key.as_str().unwrap_or("");

            if key_str == "any_of" || key_str == "one_of" || key_str == "all_of" {
                // A non-list branch keyword used to be skipped, leaving a clause with no
                // alternatives that matches every event: a typo widened the whole rule.
                let Some(seq) = value.as_sequence() else {
                    return Err(RuleParseError::NotASequence {
                        clause: key_str.to_string(),
                        value: describe_value(value),
                        line: source.line_of(key_str),
                    });
                };
                if key_str == "all_of" {
                    all_of_branches.extend(parse_branches(seq, source)?);
                } else {
                    alternatives.extend(parse_branches(seq, source)?);
                }
            } else {
                // Top-level required filter (e.g., "kind: config.change")
                required.push(parse_single_predicate(key_str, value, source)?);
            }
        }
    }

    Ok(MatchClause {
        required,
        alternatives,
        all_of_branches,
    })
}

/// Parse a single predicate from a field name and value.
fn parse_single_predicate(
    field: &str,
    value: &Value,
    source: &Source<'_>,
) -> Result<PredicateCondition, RuleParseError> {
    // If value is a mapping, it's a predicate operator. Every key must be one the parser
    // implements: a misspelt operator used to be skipped, which quietly made the rule wider.
    if let Some(map) = value.as_mapping() {
        let mut operator: Option<(&str, &Value)> = None;
        for (key, val) in map {
            let Some(op_key) = key.as_str() else {
                continue;
            };
            if !is_known_operator(op_key) {
                return Err(source.unknown(op_key));
            }
            if let Some((first, _)) = operator {
                // Two operators used to keep the first and drop the rest, which widened the
                // rule: `score: {gte: 50, lt: 90}` matched `score: 900`.
                return Err(RuleParseError::InvalidField {
                    field: field.to_string(),
                    value: format!("{first}, {op_key}"),
                    expected: "one operator per field".into(),
                });
            }
            operator = Some((op_key, val));
        }
        if let Some((op_key, val)) = operator {
            return parse_operator(op_key, val, field, source);
        }
    }

    // If value is a scalar string, it's an equality check
    if let Some(s) = value.as_str() {
        return Ok(PredicateCondition {
            op: Predicate::Eq(s.to_string()),
            field: field.to_string(),
        });
    }

    // If value is a sequence, it's a list of allowed values (implicit in)
    if let Some(seq) = value.as_sequence() {
        let list: Vec<String> = seq
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect();
        return Ok(PredicateCondition {
            op: Predicate::In(list),
            field: field.to_string(),
        });
    }

    // If value is a bool
    if let Some(b) = value.as_bool() {
        return Ok(PredicateCondition {
            op: Predicate::Eq(b.to_string()),
            field: field.to_string(),
        });
    }

    // If value is a number
    if let Some(n) = value.as_i64() {
        return Ok(PredicateCondition {
            op: Predicate::Eq(n.to_string()),
            field: field.to_string(),
        });
    }

    Err(RuleParseError::PredicateError {
        predicate: "unknown".into(),
        source: format!("could not parse predicate for field '{field}'"),
    })
}

/// Compile a `matches` pattern. A bad pattern is a rule error at load time, never a matcher
/// that silently matches nothing.
fn compile_pattern(pattern: &str) -> Result<Regex, RuleParseError> {
    Regex::new(pattern).map_err(|error| RuleParseError::PredicateError {
        predicate: "matches".into(),
        source: format!(
            "invalid pattern {pattern:?}: {}",
            first_line(&error.to_string())
        ),
    })
}

/// The first line of a multi-line error, for a message that stays readable.
fn first_line(message: &str) -> &str {
    message.lines().next().unwrap_or(message)
}

/// The operators the parser implements — the closed vocabulary from `docs/detection-spec.md` §3.3.
fn is_known_operator(name: &str) -> bool {
    matches!(
        name,
        "startswith"
            | "matches"
            | "in"
            | "not_in"
            | "exists"
            | "canary_label"
            | "gt"
            | "lt"
            | "gte"
            | "lte"
    )
}

/// Build the condition for one operator, after `is_known_operator` accepted its name.
fn parse_operator(
    op_key: &str,
    val: &Value,
    field: &str,
    source: &Source<'_>,
) -> Result<PredicateCondition, RuleParseError> {
    let string = |name: &str| -> Result<String, RuleParseError> {
        val.as_str()
            .map(|text| text.to_string())
            .ok_or_else(|| RuleParseError::PredicateError {
                predicate: name.into(),
                source: "expected string".into(),
            })
    };
    let strings = |val: &Value| -> Vec<String> {
        val.as_sequence()
            .map(|seq| {
                seq.iter()
                    .filter_map(|item| item.as_str().map(|text| text.to_string()))
                    .collect()
            })
            .unwrap_or_default()
    };

    let op = match op_key {
        "startswith" => Predicate::StartsWith(string("startswith")?),
        "matches" => Predicate::Matches(compile_pattern(&string("matches")?)?),
        "in" => Predicate::In(strings(val)),
        "not_in" => Predicate::NotIn(strings(val)),
        "exists" => Predicate::Exists,
        "canary_label" => Predicate::CanaryLabel,
        "gt" | "lt" | "gte" | "lte" => {
            let number = val.as_f64().ok_or_else(|| RuleParseError::PredicateError {
                predicate: op_key.to_string(),
                source: "expected number".into(),
            })?;
            match op_key {
                "gt" => Predicate::Gt(number),
                "lt" => Predicate::Lt(number),
                "gte" => Predicate::Gte(number),
                _ => Predicate::Lte(number),
            }
        }
        // `is_known_operator` rejects everything else before this point.
        _ => return Err(source.unknown(op_key)),
    };

    Ok(PredicateCondition {
        op,
        field: field.to_string(),
    })
}
