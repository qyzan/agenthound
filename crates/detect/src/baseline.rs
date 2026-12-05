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

/// §5's window: learn mode runs for the first seven days after install.
pub const LEARN_WINDOW_SECS: u64 = 7 * 24 * 60 * 60;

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
    /// When this profile began, unix seconds — the clock §5's window is judged on (T-221).
    pub started_unix: u64,
    /// The install it was built for, `family@version`: a different one is a new install and starts
    /// this family's profile over, and only this family's (§5, T-221).
    pub signature: String,
    /// §5's summary is emitted once per family (T-221).
    pub notice_sent: bool,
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
            started_unix: 0,
            signature: String::new(),
            notice_sent: false,
        }
    }

    /// A profile that began at `started_unix` for the install `signature` (T-221).
    pub fn since(started_unix: u64, signature: &str) -> Self {
        Self {
            started_unix,
            signature: signature.to_string(),
            ..Self::new()
        }
    }

    /// §5's seven days, on the injected clock.
    pub fn ready_at(&self, now: u64) -> bool {
        now.saturating_sub(self.started_unix) >= LEARN_WINDOW_SECS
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
    /// The same start on unix seconds: the clock a test can step (T-221).
    learn_start_unix: u64,
    /// How many findings learn mode has withheld (§5's "counted", T-221).
    suppressed: u64,
}

impl LearnEngine {
    /// Create a new learn engine. Learn mode starts active.
    pub fn new() -> Self {
        Self {
            profiles: HashMap::new(),
            learn_mode_active: true,
            learn_start: Instant::now(),
            learn_start_unix: 0,
            suppressed: 0,
        }
    }

    /// A learner whose window began at `started_unix` (T-221).
    pub fn since(started_unix: u64) -> Self {
        Self {
            learn_start_unix: started_unix,
            ..Self::new()
        }
    }

    /// §5's day number, 1-based and capped at seven, on the injected clock.
    pub fn day_at(&self, now: u64) -> u32 {
        let day = now.saturating_sub(self.learn_start_unix) / (24 * 60 * 60) + 1;
        u32::try_from(day).unwrap_or(7).min(7)
    }

    /// Whether the seven-day window is still open on the injected clock.
    pub fn learning_at(&self, now: u64) -> bool {
        now.saturating_sub(self.learn_start_unix) < LEARN_WINDOW_SECS
    }

    /// Observe an event under the install signature that produced it. A signature that differs
    /// from the profile's starts that family's profile over — a new install or version resets one
    /// family, never the others (§5, T-221).
    pub fn observe_signed(
        &mut self,
        family: &str,
        signature: &str,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
        now: u64,
    ) {
        let profile = self
            .profiles
            .entry(family.to_string())
            .or_insert_with(|| BaselineProfile::since(now, signature));
        if !signature.is_empty() && !profile.signature.is_empty() && profile.signature != signature
        {
            *profile = BaselineProfile::since(now, signature);
        } else if profile.signature.is_empty() {
            profile.signature = signature.to_string();
        }
        profile.observe_event(class, egress_bytes, endpoint);
    }

    /// §5's decision on the injected clock: D1/D2 are never suppressed; a D3/D4 finding is only
    /// while the window is open and only when it looks ordinary for its family.
    pub fn should_suppress_at(
        &self,
        now: u64,
        family: &str,
        tier: &crate::rules::Tier,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) -> (bool, String) {
        if matches!(tier, crate::rules::Tier::D1 | crate::rules::Tier::D2) {
            return (false, String::new());
        }
        if !self.learning_at(now) {
            return (false, String::new());
        }
        match self.typical_reason(family, class, egress_bytes, endpoint) {
            Some(reason) => (true, reason),
            None => (false, String::new()),
        }
    }

    /// §5's one "baseline ready" summary: `Some` on the first call after this family's window has
    /// closed, `None` before that and on every call afterwards.
    pub fn take_notice(&mut self, family: &str, now: u64) -> Option<String> {
        let profile = self.profiles.get_mut(family)?;
        if !profile.ready_at(now) || profile.notice_sent {
            return None;
        }
        profile.notice_sent = true;
        Some(baseline_summary(family, profile))
    }

    /// One finding was withheld by learn mode (T-221).
    pub fn note_suppressed(&mut self) {
        self.suppressed += 1;
    }

    /// How many findings learn mode has withheld.
    pub fn suppressed(&self) -> u64 {
        self.suppressed
    }

    /// The reason a finding is "typical" for a family, if it is.
    fn typical_reason(
        &self,
        family: &str,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) -> Option<String> {
        let profile = self.profiles.get(family)?;
        // §5: the destination is the strong half — a family that never talks to this host has no
        // baseline for it, whatever it read. The measurement has to agree too: the volume it sent,
        // or (when the finding carries no volume) the class it read.
        let endpoint = endpoint.filter(|endpoint| profile.is_known_endpoint(endpoint))?;
        let mut reasons = vec![format!("known endpoint {endpoint}")];
        if let Some(bytes) = egress_bytes {
            let (p25, p75) = profile.typical_egress_range()?;
            if !(p25..=p75).contains(&bytes) {
                return None;
            }
            reasons.push(format!("typical egress volume {bytes}"));
        } else {
            let class = class.filter(|class| profile.is_typical_secret(class))?;
            reasons.push(format!("typical secret class {class}"));
        }
        Some(reasons.join(", "))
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
        tier: &crate::rules::Tier,
        class: Option<&str>,
        egress_bytes: Option<u64>,
        endpoint: Option<&str>,
    ) -> (bool, String) {
        // D1/D2 are never suppressed
        if tier == &crate::rules::Tier::D1 || tier == &crate::rules::Tier::D2 {
            return (false, "".to_string());
        }

        // In learn mode, check if this falls within the baseline
        if !self.learn_mode_active {
            return (false, "".to_string());
        }

        let profile = self.profiles.get(family);
        match profile {
            Some(_) => match self.typical_reason(family, class, egress_bytes, endpoint) {
                Some(reason) => (true, reason),
                None => (false, String::new()),
            },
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
        baseline_summary(family, profile)
    }
}

/// §5's "baseline ready" summary for one family: what it learned, so the user knows what stops
/// being notable (T-221).
fn baseline_summary(family: &str, profile: &BaselineProfile) -> String {
    let mut summary = format!("baseline ready for family {family}\n");
    summary += &format!("  events observed: {}\n", profile.event_count);
    if let Some((p25, p75)) = profile.typical_egress_range() {
        summary += &format!("  typical egress range: {p25} - {p75} bytes\n");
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

impl Default for LearnEngine {
    fn default() -> Self {
        Self::new()
    }
}
