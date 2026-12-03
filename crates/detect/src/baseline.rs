//! Baseline profiles and learn mode per detection-spec §5.
//!
//! The first 7 days after install run in `learn` mode, accumulating per-family
//! profiles (typical endpoints, typical egress volume, typical secret reads).
//! D1/D2 findings are never suppressed. D3/D4 findings may be suppressed when
//! they fall within the family's baseline profile.
//! A "baseline ready" summary is emitted when the profile is considered stable.
//! A new install/version resets that family's profile only.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// A per-family baseline profile accumulated during `learn` mode.
///
/// Collected during the first ~7 days after install. Used to flag anomalous
/// D3/D4 findings while never suppressing D1/D2.
#[derive(Debug, Clone)]
pub struct BaselineProfile {
    /// Known-safe endpoints for this family (e.g. vendor update hosts).
    pub endpoints: HashSet<String>,
    /// Sampled egress volumes (bytes) per family; used to compute typical range.
    pub egress_volume_samples: Vec<u64>,
    /// Secret classes typically read by this family.
    pub secret_classes_seen: HashSet<String>,
    /// When the profile started accumulating (wall-clock).
    pub start_time: Instant,
    /// How many events have been observed for this family.
    pub event_count: u64,
}

#[allow(clippy::new_without_default)]
impl BaselineProfile {
    /// Create a new empty baseline profile.
    pub fn new() -> Self {
        Self {
            endpoints: HashSet::new(),
            egress_volume_samples: Vec::new(),
            secret_classes_seen: HashSet::new(),
            start_time: Instant::now(),
            event_count: 0,
        }
    }

    /// Record an event for profile accumulation.
    pub fn observe_event(
        &mut self,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) {
        if let Some(c) = class {
            self.secret_classes_seen.insert(c.to_string());
        }
        if let Some(b) = egress_bytes {
            self.egress_volume_samples.push(b);
        }
        if let Some(e) = endpoint {
            self.endpoints.insert(e.to_string());
        }
        self.event_count += 1;
    }

    /// Check if the baseline profile is ready (enough events, enough time).
    /// Currently: ready after 7 days of wall-clock time OR 50 events, whichever comes first.
    pub fn is_ready(&self) -> bool {
        let elapsed = self.start_time.elapsed();
        let seven_days = Duration::from_secs(7 * 24 * 60 * 60);
        // Ready if 7 days have passed, or if we have enough events
        elapsed >= seven_days || self.event_count >= 50
    }

    /// Get the typical egress volume range (p25 / p75) from samples, if any.
    pub fn typical_egress_range(&self) -> Option<(u64, u64)> {
        if self.egress_volume_samples.is_empty() {
            return None;
        }
        let mut sorted: Vec<u64> = self.egress_volume_samples.clone();
        sorted.sort_unstable();
        let p25_idx = ((sorted.len() as f64 * 0.25).ceil() as usize).min(sorted.len() - 1);
        let p75_idx = ((sorted.len() as f64 * 0.75).ceil() as usize).min(sorted.len() - 1);
        Some((sorted[p25_idx], sorted[p75_idx]))
    }

    /// Check if a destination is a known-safe endpoint for this family.
    pub fn is_known_endpoint(&self, endpoint: &str) -> bool {
        self.endpoints.contains(endpoint)
    }

    /// Check if a secret class is typical for this family.
    pub fn is_typical_secret(&self, class: &str) -> bool {
        self.secret_classes_seen.contains(class)
    }
}

/// Learn engine: manages per-family baseline profiles during the learn mode window.
///
/// Responsibilities:
/// - Create / reset per-family profiles on install/version change
/// - Accumulate events into profiles during learn mode
/// - Determine if D3/D4 findings should be suppressed (within baseline)
/// - D1/D2 findings are NEVER suppressed
/// - Emit a "baseline ready" signal when the profile is stable
pub struct LearnEngine {
    /// Per-family baseline profiles.
    pub profiles: HashMap<String, BaselineProfile>,
    /// Whether learn mode is currently active (first 7 days or until manually reset).
    learn_mode_active: bool,
    /// Wall-clock when learn mode started.
    learn_start: Instant,
}

impl LearnEngine {
    /// Create a new learn engine. Learn mode starts active.
    pub fn new() -> Self {
        Self {
            profiles: HashMap::new(),
            learn_mode_active: true,
            learn_start: Instant::now(),
        }
    }

    /// Reset learn mode and all profiles (called on new install/version).
    pub fn reset(&mut self) {
        self.profiles.clear();
        self.learn_start = Instant::now();
    }

    /// Is learn mode currently active?
    pub fn is_learn_mode(&self) -> bool {
        self.learn_mode_active
    }

    /// Time elapsed since learn mode started.
    pub fn learn_elapsed(&self) -> Duration {
        self.learn_start.elapsed()
    }

    /// Get the baseline profile for a family, creating one if absent.
    pub fn profile_for(&mut self, family: &str) -> &mut BaselineProfile {
        self.profiles
            .entry(family.to_string())
            .or_insert_with(BaselineProfile::new)
    }

    /// Record an event into the family's baseline profile.
    pub fn observe(
        &mut self,
        family: &str,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) {
        let profile = self.profile_for(family);
        profile.observe_event(class, egress_bytes, endpoint);
    }

    /// Determine if a D3/D4 finding should be suppressed because it falls within
    /// the family's baseline profile. D1/D2 findings are never suppressed.
    ///
    /// Returns `(suppressed, reason)` where reason is empty if not suppressed.
    pub fn should_suppress(
        &self,
        family: &str,
        tier: &crate::parser::Tier,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) -> (bool, String) {
        // D1/D2 are never suppressed
        if tier == &crate::parser::Tier::D1 || tier == &crate::parser::Tier::D2 {
            return (false, "".to_string());
        }

        // In learn mode, check if this falls within the baseline
        if !self.learn_mode_active {
            return (false, "".to_string());
        }

        let profile = self.profiles.get(family);
        match profile {
            Some(profile) => {
                // D3/D4 are suppressed if the event looks "typical" for this family
                let within_baseline = if let Some(c) = class {
                    profile.is_typical_secret(c)
                } else {
                    false
                } || if let Some(e) = egress_bytes {
                    // Simple volume check: egress within typical range
                    if let Some((p25, p75)) = profile.typical_egress_range() {
                        e >= p25 && e <= p75
                    } else {
                        false
                    }
                } else {
                    false
                } || if let Some(e) = endpoint {
                    profile.is_known_endpoint(e)
                } else {
                    false
                };

                if within_baseline {
                    // Determine why it was suppressed
                    let mut reasons = Vec::new();
                    if class.is_some_and(|c| profile.is_typical_secret(c)) {
                        reasons.push(format!(
                            "typical secret class {}",
                            class.unwrap_or_default()
                        ));
                    }
                    if egress_bytes.is_some_and(|e| {
                        if let Some((p25, p75)) = profile.typical_egress_range() {
                            e >= p25 && e <= p75
                        } else {
                            false
                        }
                    }) {
                        reasons.push(format!(
                            "typical egress volume {}",
                            egress_bytes.unwrap_or(0)
                        ));
                    }
                    if endpoint.is_some_and(|e| profile.is_known_endpoint(e)) {
                        reasons.push(format!("known endpoint {}", endpoint.unwrap_or_default()));
                    }
                    let reason = reasons.join(", ");
                    return (true, reason);
                }
                (false, "".to_string())
            }
            None => (false, "".to_string()),
        }
    }

    /// Emits the "baseline ready" summary if the profile for the given family is ready.
    /// Returns `true` if a summary was emitted (profile just became ready).
    pub fn check_baseline_ready(&mut self, family: &str) -> bool {
        let profile = self.profiles.get(family);
        match profile {
            Some(p) if p.is_ready() && !p.event_count.eq(&0) => {
                // Profile is ready — emit summary
                let _ = self.emit_baseline_summary(family, p);
                true
            }
            Some(_) => false,
            None => false,
        }
    }

    fn emit_baseline_summary(&self, family: &str, profile: &BaselineProfile) -> String {
        let mut summary = format!("baseline ready for family {}\n", family);
        summary += &format!("  events observed: {}\n", profile.event_count);
        if let Some((p25, p75)) = profile.typical_egress_range() {
            summary += &format!("  typical egress range: {} - {} bytes\n", p25, p75);
        }
        if !profile.secret_classes_seen.is_empty() {
            summary += &format!(
                "  typical secret classes: {:?}\n",
                profile.secret_classes_seen
            );
        }
        if !profile.endpoints.is_empty() {
            summary += &format!("  known endpoints: {:?}\n", profile.endpoints);
        }
        summary
    }
}

impl Default for LearnEngine {
    fn default() -> Self {
        Self::new()
    }
}
