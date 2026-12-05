//! Scoring, confidence, presentation, and dedupe keys per detection-spec §4 and §6.

use crate::rules::Tier;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Base score per tier (detection-spec §4).
pub fn base_score(tier: &Tier) -> i32 {
    match tier {
        Tier::D1 => 95,
        Tier::D2 => 82,
        Tier::D3 => 70,
        Tier::D4 => 45,
    }
}

/// The same base, named as the events carry it (`tier: D3`).
pub fn base_score_named(tier: &str) -> i32 {
    match tier {
        "D1" => 95,
        "D2" => 82,
        "D3" => 70,
        _ => 45,
    }
}

/// A scoring modifier with its delta and a human-readable name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Modifier {
    pub name: String,
    pub delta: i32,
}

impl Modifier {
    pub fn new(name: impl Into<String>, delta: i32) -> Self {
        Self {
            name: name.into(),
            delta,
        }
    }
}

/// Modifier delta constants (detection-spec §4).
pub const MOD_DESTINATION_NEVER_SEEN: i32 = 15;
pub const MOD_DESTINATION_VPS_PROXY: i32 = 10;
pub const MOD_EGRESS_VOLUME_ANOMALY: i32 = 10;
pub const MOD_CONFIG_CHANGED_SAME_EPISODE: i32 = 20;
pub const MOD_DESTINATION_IN_IOC: i32 = 30;
pub const MOD_PACKAGE_INSTALLED_RECENTLY: i32 = 15;
pub const MOD_DESTINATION_DECLARED_ENDPOINT: i32 = -40;

/// Cap on the modifier sum (±40) to keep one benign signal from dominating.
pub const MODIFIER_CAP: i32 = 40;

/// Dedupe window in "mono" units (10 minutes ≈ 600_000_000_000 nanoseconds).
/// For scoring tests we use a simple mono-based window.
pub const DEDUPE_WINDOW_MONO: u64 = 600_000_000_000;

/// Compute the final score from a tier and a list of modifiers.
///
/// `score = clamp(base(tier) + capped_sum(modifiers), 0, 100)`
/// where `capped_sum` clamps the modifier sum to ±40.
pub fn compute_score(tier: &Tier, modifiers: &[Modifier]) -> u32 {
    score_from_base(base_score(tier), modifiers)
}

/// The same formula from a base already chosen — the runtime reads the tier off the finding.
pub fn score_from_base(base: i32, modifiers: &[Modifier]) -> u32 {
    let raw_sum: i32 = modifiers.iter().map(|m| m.delta).sum();
    let capped = raw_sum.clamp(-MODIFIER_CAP, MODIFIER_CAP);
    (base + capped).clamp(0, 100) as u32
}

/// Apply the canary-marker override: if a canary was observed on the wire,
/// the score becomes 100 (certainty).
pub fn apply_canary_override(score: u32, canary_observed: bool) -> u32 {
    if canary_observed { 100 } else { score }
}

/// Confidence level, separate from severity (detection-spec §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// D1
    Certain,
    /// D2 / D3
    Likely,
    /// D4
    Possible,
}

pub fn confidence(tier: &Tier) -> Confidence {
    match tier {
        Tier::D1 => Confidence::Certain,
        Tier::D2 | Tier::D3 => Confidence::Likely,
        Tier::D4 => Confidence::Possible,
    }
}

/// Presentation level based on score threshold (detection-spec §4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presentation {
    /// ≥ 80 — toast + tray badge
    Critical,
    /// 60–79 — one card, batched per episode
    High,
    /// 40–59 — timeline only
    Info,
    /// < 40 — evidence retained, never shown
    Log,
}

/// The severity word §4's band gives a firing: the alert envelope carries this, not the rule's
/// own severity, so the presentation and the score cannot disagree (T-217).
pub fn severity_for(score: u32) -> &'static str {
    match presentation(score) {
        Presentation::Critical => "critical",
        Presentation::High => "high",
        Presentation::Info => "info",
        Presentation::Log => "log",
    }
}

pub fn presentation(score: u32) -> Presentation {
    if score >= 80 {
        Presentation::Critical
    } else if score >= 60 {
        Presentation::High
    } else if score >= 40 {
        Presentation::Info
    } else {
        Presentation::Log
    }
}

/// A dedupe key: (rule, session, dedupe_fields).
/// One finding per key per 10-minute window.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DedupeKey {
    pub rule_id: String,
    pub session_id: String,
    pub dedupe_fields: Vec<String>,
}

impl DedupeKey {
    pub fn new(
        rule_id: impl Into<String>,
        session_id: impl Into<String>,
        dedupe_fields: Vec<String>,
    ) -> Self {
        Self {
            rule_id: rule_id.into(),
            session_id: session_id.into(),
            dedupe_fields,
        }
    }

    /// Compute a hash of this key for use in dedupe sets.
    pub fn hash_key(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.rule_id.hash(&mut hasher);
        self.session_id.hash(&mut hasher);
        for f in &self.dedupe_fields {
            f.hash(&mut hasher);
        }
        hasher.finish()
    }
}

/// Check whether two dedupe keys are the same (for deduplication).
pub fn dedupe_keys_equal(a: &DedupeKey, b: &DedupeKey) -> bool {
    a == b
}

/// Check if a new finding should be suppressed because an existing finding
/// with the same dedupe key exists within the dedupe window.
pub fn is_duplicate_dedupe(
    new_key: &DedupeKey,
    new_mono: u64,
    existing: &[(DedupeKey, u64)],
) -> bool {
    existing
        .iter()
        .any(|(key, mono)| key == new_key && new_mono.saturating_sub(*mono) <= DEDUPE_WINDOW_MONO)
}
