//! Episode materialisation, verdicts, and merge logic per detection-spec §2 and §6.

use crate::scoring::{Confidence, DedupeKey, Presentation};

/// An egress record within an episode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EgressRecord {
    pub sni: String,
    pub bytes: u64,
    pub first_seen: bool,
}

/// An episode of contiguous activity inside a session (detection-spec §2).
/// Closed by idle > 90 s.
#[derive(Debug, Clone)]
pub struct Episode {
    pub session_id: String,
    pub start_mono: u64,
    pub end_mono: u64,
    /// Secret classes read during this episode.
    pub reads: Vec<String>,
    /// File paths written during this episode.
    pub writes: Vec<String>,
    /// Egress records.
    pub egress: Vec<EgressRecord>,
    /// Config deltas observed.
    pub config_deltas: Vec<String>,
    /// Markers observed (canary, IOC, untrusted content).
    pub markers: Vec<String>,
}

impl Episode {
    pub fn new(session_id: impl Into<String>, start_mono: u64) -> Self {
        Self {
            session_id: session_id.into(),
            start_mono,
            end_mono: start_mono,
            reads: Vec::new(),
            writes: Vec::new(),
            egress: Vec::new(),
            config_deltas: Vec::new(),
            markers: Vec::new(),
        }
    }

    /// Duration of the episode in mono units.
    pub fn duration(&self) -> u64 {
        self.end_mono.saturating_sub(self.start_mono)
    }

    /// Check if this episode overlaps with another (by mono time range).
    pub fn overlaps(&self, other: &Episode) -> bool {
        self.start_mono <= other.end_mono && other.start_mono <= self.end_mono
    }

    /// Check if an event (by mono timestamp) belongs to this episode.
    /// An event belongs if it falls within [start_mono, end_mono + 90s idle].
    pub fn contains_mono(&self, mono: u64, idle_threshold: u64) -> bool {
        mono >= self.start_mono && mono <= self.end_mono + idle_threshold
    }
}

/// Idle threshold for episode closure: 90 seconds.
pub const EPISODE_IDLE_THRESHOLD: u64 = 90_000_000_000;

/// Materialise an episode from a list of events.
/// Events are grouped by session; contiguous activity within 90s idle forms one episode.
pub fn materialise_episodes(session_id: &str, events: &[serde_yaml::Value]) -> Vec<Episode> {
    if events.is_empty() {
        return Vec::new();
    }

    // Sort events by mono timestamp
    let mut sorted: Vec<&serde_yaml::Value> = events.iter().collect();
    sorted.sort_by_key(|e| e.get("mono").and_then(|v| v.as_u64()).unwrap_or(0));

    let mut episodes: Vec<Episode> = Vec::new();
    let mut current: Option<Episode> = None;

    for event in &sorted {
        let mono = event.get("mono").and_then(|v| v.as_u64()).unwrap_or(0);

        // Determine if we need a new episode (idle > 90s)
        let need_new = match &current {
            None => true,
            Some(ep) => mono.saturating_sub(ep.end_mono) > EPISODE_IDLE_THRESHOLD,
        };

        if need_new {
            if let Some(ep) = current.take() {
                episodes.push(ep);
            }
            current = Some(Episode::new(session_id, mono));
        }

        if let Some(ep) = &mut current {
            ep.end_mono = mono;
            // Extract reads
            if let Some(class) = event.get("class").and_then(|v| v.as_str()) {
                if event.get("kind").and_then(|v| v.as_str()) == Some("file.read")
                    && !ep.reads.contains(&class.to_string())
                {
                    ep.reads.push(class.to_string());
                }
            }
            // Extract writes
            if let Some(path) = event.get("path").and_then(|v| v.as_str()) {
                if event.get("kind").and_then(|v| v.as_str()) == Some("file.write")
                    && !ep.writes.contains(&path.to_string())
                {
                    ep.writes.push(path.to_string());
                }
            }
            // Extract egress
            if event.get("kind").and_then(|v| v.as_str()) == Some("net.egress") {
                let sni = event
                    .get("dst")
                    .and_then(|d| d.get("sni"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let bytes = event.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
                let first_seen = event
                    .get("dst_first_seen")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false);
                ep.egress.push(EgressRecord {
                    sni,
                    bytes,
                    first_seen,
                });
            }
            // Extract config deltas
            if event.get("kind").and_then(|v| v.as_str()) == Some("config.change") {
                if let Some(key) = event.get("key").and_then(|v| v.as_str()) {
                    if !ep.config_deltas.contains(&key.to_string()) {
                        ep.config_deltas.push(key.to_string());
                    }
                }
            }
            // Extract markers
            if let Some(markers) = event.get("markers").and_then(|v| v.as_sequence()) {
                for m in markers {
                    if let Some(s) = m.as_str() {
                        if !ep.markers.contains(&s.to_string()) {
                            ep.markers.push(s.to_string());
                        }
                    }
                }
            }
        }
    }

    if let Some(ep) = current.take() {
        episodes.push(ep);
    }

    episodes
}

/// A verdict/finding produced by the detection engine.
#[derive(Debug, Clone)]
pub struct Verdict {
    pub rule_id: String,
    pub score: u32,
    pub confidence: Confidence,
    pub presentation: Presentation,
    pub evidence_ids: Vec<String>,
    pub episode_id: Option<String>,
    pub dedupe_key: DedupeKey,
    pub timestamp_mono: u64,
}

impl Verdict {
    pub fn new(
        rule_id: impl Into<String>,
        score: u32,
        confidence: Confidence,
        presentation: Presentation,
        dedupe_key: DedupeKey,
        timestamp_mono: u64,
    ) -> Self {
        Self {
            rule_id: rule_id.into(),
            score,
            confidence,
            presentation,
            evidence_ids: Vec::new(),
            episode_id: None,
            dedupe_key,
            timestamp_mono,
        }
    }
}

/// Check if two verdicts should be merged.
/// Verdicts are merged if they come from overlapping episodes or are related rules.
pub fn should_merge(a: &Verdict, b: &Verdict) -> bool {
    // Same episode → merge
    if a.episode_id.is_some() && a.episode_id == b.episode_id {
        return true;
    }
    // Same session (via dedupe key) and within time proximity → merge
    if a.dedupe_key.session_id == b.dedupe_key.session_id
        && a.timestamp_mono.abs_diff(b.timestamp_mono) <= 90_000_000_000
    {
        return true;
    }
    false
}

/// Merge a list of verdicts into consolidated verdicts.
/// Verdicts that should be merged are combined: evidence_ids are unioned,
/// score is max, presentation is max severity.
pub fn merge_verdicts(verdicts: &[Verdict]) -> Vec<Verdict> {
    if verdicts.is_empty() {
        return Vec::new();
    }

    let mut merged: Vec<Verdict> = Vec::new();

    for v in verdicts {
        // Find an existing merged verdict to merge into
        let mut found = false;
        for m in &mut merged {
            if should_merge(m, v) {
                // Merge evidence ids
                for eid in &v.evidence_ids {
                    if !m.evidence_ids.contains(eid) {
                        m.evidence_ids.push(eid.clone());
                    }
                }
                // Take max score
                if v.score > m.score {
                    m.score = v.score;
                }
                // Take max presentation
                if presentation_rank(v.presentation) > presentation_rank(m.presentation) {
                    m.presentation = v.presentation;
                }
                found = true;
                break;
            }
        }
        if !found {
            merged.push(v.clone());
        }
    }

    merged
}

fn presentation_rank(p: Presentation) -> u8 {
    match p {
        Presentation::Log => 0,
        Presentation::Info => 1,
        Presentation::High => 2,
        Presentation::Critical => 3,
    }
}

/// Check if a verdict is a duplicate of an existing one within the dedupe window.
pub fn is_duplicate_verdict(new: &Verdict, existing: &[Verdict]) -> bool {
    existing.iter().any(|v| {
        v.dedupe_key == new.dedupe_key
            && new.timestamp_mono.abs_diff(v.timestamp_mono) <= crate::scoring::DEDUPE_WINDOW_MONO
    })
}
