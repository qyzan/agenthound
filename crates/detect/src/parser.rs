//! Rule parser for detection-spec §3.1 grammar.
//!
//! Parses YAML rule definitions into typed Rust structs, with validation
//! and typed error reporting.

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
    /// Regex/glob match: field matches value
    Matches(String),
    /// Value is in list: field in [val1, val2, ...]
    In(Vec<String>),
    /// Value is not in list: field not_in [val1, val2, ...]
    NotIn(Vec<String>),
    /// Field exists (non-null)
    Exists,
    /// Field matches a canary label in the canary registry
    CanaryLabel,
}

impl fmt::Display for Predicate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Predicate::Eq(v) => write!(f, "eq({v})"),
            Predicate::StartsWith(v) => write!(f, "startswith({v})"),
            Predicate::Matches(v) => write!(f, "matches({v})"),
            Predicate::In(vals) => write!(f, "in({})", vals.join(", ")),
            Predicate::NotIn(vals) => write!(f, "not_in({})", vals.join(", ")),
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
    /// Evaluate this condition against an event value.
    /// Returns true if the predicate matches.
    pub fn evaluate(&self, event: &Value) -> bool {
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
            Predicate::Matches(pattern) => {
                if let Value::String(s) = &value {
                    s.contains(pattern)
                } else {
                    false
                }
            }
            Predicate::In(vals) => {
                if let Value::String(s) = &value {
                    vals.contains(s)
                } else {
                    false
                }
            }
            Predicate::NotIn(vals) => {
                if let Value::String(s) = &value {
                    !vals.contains(s)
                } else {
                    false
                }
            }
            Predicate::Exists => !value.is_null(),
            // CanaryLabel: matches a DNS label or SNI hostname component against
            // the canary registry. Without the registry, this is a placeholder.
            Predicate::CanaryLabel => false,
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
    /// If true, this step can match multiple times (accumulate)
    pub repeat: bool,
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
    /// Optional: time window in seconds for sequence/schedule rules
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
        let within = value.get("within").and_then(|v| {
            if let Some(n) = v.as_u64() {
                Some(n)
            } else if let Some(s) = v.as_str() {
                // Handle "120s" format
                s.trim_end_matches('s').parse::<u64>().ok()
            } else {
                None
            }
        });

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
            Some(parse_match_clause(match_val, source)?)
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
            RuleParseError::UnknownPredicate { predicate, line } => match line {
                Some(line) => write!(f, "unknown predicate '{predicate}' at line {line}"),
                None => write!(f, "unknown predicate '{predicate}'"),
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
    // If the rule is "on: event", match against the event's match clause
    if rule.on == "event" {
        if let Some(match_clause) = &rule.match_clause {
            evaluate_match_clause(match_clause, event)
        } else {
            false
        }
    } else {
        false
    }
}

/// Evaluate a match clause against an event.
pub fn evaluate_match_clause(clause: &MatchClause, event: &Value) -> bool {
    // Required predicates must ALL match
    let required_ok = clause.required.iter().all(|p| p.evaluate(event));

    // any_of/one_of: at least one branch must match (OR between branches)
    let any_ok = if clause.alternatives.is_empty() {
        true
    } else {
        clause
            .alternatives
            .iter()
            .any(|branch| branch.iter().all(|p| p.evaluate(event)))
    };

    // all_of: ALL branches must match (AND between branches)
    let all_ok = if clause.all_of_branches.is_empty() {
        true
    } else {
        clause
            .all_of_branches
            .iter()
            .all(|branch| branch.iter().all(|p| p.evaluate(event)))
    };

    required_ok && any_ok && all_ok
}

impl MatchClause {
    /// Parse a match clause from a serde_yaml::Value, without rule text: the same parse as
    /// `from_yaml`, but an unknown predicate can only be named, not located.
    pub fn from_value(val: &Value) -> Result<Self, RuleParseError> {
        parse_match_clause(val, &Source(""))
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
            Some(where_value) => Some(parse_match_clause(where_value, source)?),
            None => None,
        };
        steps.push(SequenceStep {
            kind: kind.to_string(),
            where_clause,
            absent: map.get("absent").and_then(|v| v.as_bool()).unwrap_or(false),
            repeat: map.get("repeat").and_then(|v| v.as_bool()).unwrap_or(false),
        });
    }
    Ok(steps)
}

/// Parse a match clause from a serde_yaml::Value.
fn parse_match_clause(val: &Value, source: &Source<'_>) -> Result<MatchClause, RuleParseError> {
    let mut required = Vec::new();
    let mut alternatives = Vec::new(); // Vec of Vec of PredCondition (any_of/one_of branches)
    let mut all_of_branches = Vec::new(); // Vec of Vec of PredCondition (all_of branches)

    if let Some(map) = val.as_mapping() {
        for (key, value) in map {
            let key_str = key.as_str().unwrap_or("");

            if key_str == "any_of" || key_str == "one_of" {
                if let Some(seq) = value.as_sequence() {
                    alternatives.extend(parse_branches(seq, source)?);
                }
            } else if key_str == "all_of" {
                if let Some(seq) = value.as_sequence() {
                    all_of_branches.extend(parse_branches(seq, source)?);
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
    // If value is a mapping, it's a predicate operator
    if let Some(map) = value.as_mapping() {
        for (key, val) in map {
            let op_key = key.as_str().unwrap_or("");

            match op_key {
                "startswith" => {
                    let s = val.as_str().ok_or_else(|| RuleParseError::PredicateError {
                        predicate: "startswith".into(),
                        source: "expected string".into(),
                    })?;
                    return Ok(PredicateCondition {
                        op: Predicate::StartsWith(s.to_string()),
                        field: field.to_string(),
                    });
                }
                "matches" => {
                    let s = val.as_str().ok_or_else(|| RuleParseError::PredicateError {
                        predicate: "matches".into(),
                        source: "expected string".into(),
                    })?;
                    return Ok(PredicateCondition {
                        op: Predicate::Matches(s.to_string()),
                        field: field.to_string(),
                    });
                }
                "in" => {
                    let list = val
                        .as_sequence()
                        .map(|seq| {
                            seq.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    return Ok(PredicateCondition {
                        op: Predicate::In(list),
                        field: field.to_string(),
                    });
                }
                "not_in" => {
                    let list = val
                        .as_sequence()
                        .map(|seq| {
                            seq.iter()
                                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                                .collect()
                        })
                        .unwrap_or_default();
                    return Ok(PredicateCondition {
                        op: Predicate::NotIn(list),
                        field: field.to_string(),
                    });
                }
                "exists" => {
                    return Ok(PredicateCondition {
                        op: Predicate::Exists,
                        field: field.to_string(),
                    });
                }
                "canary_label" => {
                    return Ok(PredicateCondition {
                        op: Predicate::CanaryLabel,
                        field: field.to_string(),
                    });
                }
                // A misspelt operator used to be skipped, which quietly made the rule wider.
                _ => return Err(source.unknown(op_key)),
            }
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
