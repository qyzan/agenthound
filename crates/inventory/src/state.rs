use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::persistence;
use crate::scan::{self, Fingerprint, Install};

/// Scan mode for orchestrate().
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ScanMode {
    #[default]
    Cold,
    Refresh,
    Resume,
}

impl ScanMode {
    pub fn to_string(&self) -> &'static str {
        match self {
            ScanMode::Cold => "cold",
            ScanMode::Refresh => "refresh",
            ScanMode::Resume => "resume",
        }
    }
}

impl std::str::FromStr for ScanMode {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "cold" => Ok(ScanMode::Cold),
            "refresh" => Ok(ScanMode::Refresh),
            "resume" => Ok(ScanMode::Resume),
            other => Err(format!("unknown scan mode: {other}")),
        }
    }
}

/// State tracked between scans for incremental / resume behavior.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScanState {
    /// Timestamp of the last cold (full) scan (seconds since UNIX_EPOCH).
    pub last_cold: Option<u64>,
    /// Paths that were in the last integrity tick.
    pub last_tick: HashSet<PathBuf>,
    /// Paths that changed since the last tick / cold scan.
    pub changed_since_tick: HashSet<PathBuf>,
    /// Whether a forced full scan was requested (--refresh).
    pub refresh_requested: bool,
    /// Fingerprints (mtime at ns + ctime + size + inode) of paths from the last scan, for
    /// cross-process incremental scanning.
    pub fingerprints: HashMap<PathBuf, Fingerprint>,
    /// The report a status reader scores (ADR-0010): the families of the last completed scan.
    /// `None` until a scan has finished, which is what makes `"unknown"` a real answer.
    pub report: Option<crate::posture::PostureReport>,
}

impl ScanState {
    /// Create a new empty state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record a cold scan completion with the current time.
    pub fn mark_cold(&mut self) {
        self.last_cold = Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        );
        self.changed_since_tick.clear();
    }

    /// Record an integrity tick: snapshot the given installed paths as the
    /// "last tick" set, clear changed-since-tick, and store their fingerprints.
    pub fn tick(&mut self, installed: &[Install]) {
        let mut new_tick = HashSet::new();
        for inst in installed {
            new_tick.insert(inst.path.clone());
            // Store the fingerprint for this path for future reconcile comparisons.
            self.fingerprints
                .insert(inst.path.clone(), inst.fingerprint.clone());
        }
        // Remove fingerprints for paths that are no longer installed.
        self.fingerprints.retain(|k, _| new_tick.contains(k));
        self.last_tick = new_tick;
        self.changed_since_tick.clear();
    }

    /// Detect paths that changed since the last tick / cold scan.
    /// Only marks paths as changed when the fingerprint (mtime at ns + ctime + size + inode)
    /// actually differs,
    /// or when a path is new/removed.
    pub fn reconcile(&self, current: &[Install]) -> (Self, Vec<PathBuf>) {
        let mut state = self.clone();
        let mut changed = Vec::new();

        let known: HashSet<_> = self.last_tick.iter().collect();
        let current_set: HashSet<_> = current.iter().map(|i| &i.path).collect();

        // Paths that were in the last tick but are gone = deleted
        for p in &known {
            if !current_set.contains(p) {
                changed.push(p.to_path_buf());
            }
        }

        // Paths that are new or whose fingerprint differs
        for inst in current {
            if !known.contains(&inst.path) {
                // completely new
                changed.push(inst.path.clone());
                state.last_tick.insert(inst.path.clone());
                state
                    .fingerprints
                    .insert(inst.path.clone(), inst.fingerprint.clone());
            } else {
                // existing path: check if fingerprint actually changed
                let prev_fp = state.fingerprints.get(&inst.path);
                // Every field is part of the token (mtime at ns + ctime + size + inode), so a
                // same-size rewrite inside one second still reads as changed.
                let fp_changed = match prev_fp {
                    Some(old_fp) => old_fp != &inst.fingerprint,
                    None => true, // no previous fingerprint = changed
                };
                if fp_changed {
                    changed.push(inst.path.clone());
                    state
                        .fingerprints
                        .insert(inst.path.clone(), inst.fingerprint.clone());
                }
                // Always update last_tick to keep it consistent
                state.last_tick.insert(inst.path.clone());
            }
        }

        (state, changed)
    }

    /// Mark a refresh as requested (e.g. from CLI --refresh flag).
    pub fn set_refresh(&mut self) {
        self.refresh_requested = true;
    }

    /// Consume the refresh flag, returning true if it was set.
    pub fn take_refresh(&mut self) -> bool {
        let v = self.refresh_requested;
        self.refresh_requested = false;
        v
    }
}

/// Persist state to the home's checkpoint DB for cross-session survival.
/// Falls back to JSON under the home dir if the DB is not available.
pub fn persist_state(path: &Path, state: &ScanState) -> Result<(), String> {
    // The checkpoint DB lives in the scanned home, taken from the state path's directory.
    let home = path.parent().unwrap_or(path);
    if let Ok(pool) = persistence::init_pool(home) {
        let mut conn = pool;
        let changed: Vec<PathBuf> = Vec::new();
        let added: Vec<PathBuf> = Vec::new();
        let removed: Vec<PathBuf> = Vec::new();
        // We'll use scan_mode=resume as a generic store key
        persistence::save_checkpoint(
            &mut conn,
            home,
            ScanMode::Resume,
            state,
            &changed,
            &added,
            &removed,
        )
        .map_err(|e| format!("persist D1: {e}"))?;
        return Ok(());
    }
    // Fall back to JSON under the home directory
    let data = serde_json::to_string(state).map_err(|e| format!("serialize: {e}"))?;
    if let Some(parent) = path.parent()
        && let Err(e) = std::fs::create_dir_all(parent)
    {
        return Err(format!("mkdir state dir: {e}"));
    }
    std::fs::write(path, data).map_err(|e| format!("write state: {e}"))?;
    Ok(())
}

pub fn load_state(path: &Path) -> Result<ScanState, String> {
    // The checkpoint DB lives in the scanned home, taken from the state path's directory.
    let home = path.parent().unwrap_or(path);
    if let Ok(pool) = persistence::init_pool(home) {
        let mut conn = pool;
        if let Ok(Some(state)) =
            persistence::load_latest_checkpoint(&mut conn, home, ScanMode::Resume)
        {
            return Ok(state);
        }
    }
    // Fall back to JSON under the home directory
    if !path.exists() {
        return Ok(ScanState::new());
    }
    let data = std::fs::read_to_string(path).map_err(|e| format!("read state: {e}"))?;
    let state: ScanState = serde_json::from_str(&data).map_err(|e| format!("deserialize: {e}"))?;
    Ok(state)
}

/// The posture report a finished scan left behind, read without scanning and without creating
/// anything: `None` is the honest "never scanned" answer (ADR-0010).
pub fn load_report(home: &Path) -> Option<crate::posture::PostureReport> {
    if let Some(mut conn) = persistence::open_existing(home)
        && let Ok(Some(state)) =
            persistence::load_latest_checkpoint(&mut conn, home, ScanMode::Resume)
    {
        return state.report;
    }
    let path = home.join(".inventory_state.json");
    let data = std::fs::read_to_string(&path).ok()?;
    let state: ScanState = serde_json::from_str(&data).ok()?;
    state.report
}

/// High-level orchestrator.
///
/// * `refresh` — if true, forces a full scan (clears incremental state).
/// * `cold` — if true and no prior scan, do a cold scan.
/// * `resume` — resume from previous state, only scan what changed.
/// * `tick` — run integrity tick (mtime at ns + ctime + size), update state.
pub fn orchestrate(
    home: &Path,
    refresh: bool,
    cold: bool,
    resume: bool,
) -> Result<(Vec<Install>, ScanState), String> {
    let state_path = home.join(".inventory_state.json");
    let mut state = load_state(&state_path)?;

    if refresh {
        state.set_refresh();
    }

    // A resume already records the full tick + fingerprints through `reconcile`.
    // Ticking again with the filtered (changed-only) list would forget every unchanged
    // path, so the next restart would report the whole home as changed.
    let mut reconciled = false;
    // What the posture report is built from: every install in the home, not just the changed ones.
    let mut report_installs: Vec<Install> = Vec::new();

    let installed = if state.refresh_requested || (cold && state.last_cold.is_none()) {
        // forced full or first-ever scan
        scan::scan_home(home)
    } else if cold {
        // cold-but-not-first: always do a full cold scan for simplicity
        scan::scan_home(home)
    } else if resume {
        // resume: only scan paths that changed since last tick
        let current_installs = scan::scan_home(home);
        let (new_state, changed) = state.reconcile(&current_installs);
        state = new_state;
        reconciled = true;
        // Rebuild the Install list from only the changed paths, but keep the full set for the
        // report: a resume that changed nothing must not erase the posture of every family.
        let changed_set: std::collections::HashSet<_> = changed.iter().collect();
        let changed_installs = current_installs
            .iter()
            .filter(|inst| changed_set.contains(&inst.path))
            .cloned()
            .collect();
        report_installs = current_installs;
        changed_installs
    } else {
        // normal incremental: just tick integrity, keep prior installs
        let installed = scan::scan_home(home);
        state.tick(&installed);
        return Ok((installed, state));
    };

    // run integrity tick after the scan (a resume has already ticked the full set)
    let mut final_state = state;
    if !reconciled {
        final_state.tick(&installed);
    }
    final_state.mark_cold();
    if report_installs.is_empty() {
        report_installs = installed.clone();
    }
    // §7's config-side inputs are read from the home this scan just walked (T-142).
    final_state.report = Some(crate::posture::collect(home, &report_installs));
    persist_state(&state_path, &final_state)?;

    Ok((installed, final_state))
}

// aliases
pub fn scan_cold(home: &Path) -> Result<(Vec<Install>, ScanState), String> {
    orchestrate(home, false, true, false)
}
pub fn scan_refresh(home: &Path) -> Result<(Vec<Install>, ScanState), String> {
    orchestrate(home, true, false, false)
}
pub fn scan_resume(home: &Path) -> Result<(Vec<Install>, ScanState), String> {
    orchestrate(home, false, false, true)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn state_new_is_empty() {
        let s = ScanState::new();
        assert!(s.last_cold.is_none());
        assert!(s.last_tick.is_empty());
        assert!(s.changed_since_tick.is_empty());
        assert!(!s.refresh_requested);
    }

    #[test]
    fn tick_and_reconcile() {
        let mut s = ScanState::new();
        let installs = vec![
            Install {
                family: Some("claude-code".to_string()),
                path: PathBuf::from("/tmp/claude/codex"),
                scope: "user".to_string(),
                status: "installed".to_string(),
                confidence: "confirmed".to_string(),
                binary: Some("codex".to_string()),
                fingerprint: crate::scan::Fingerprint::default(),
            },
            Install {
                family: Some("cursor".to_string()),
                path: PathBuf::from("/tmp/cursor"),
                scope: "ide".to_string(),
                status: "installed".to_string(),
                confidence: "confirmed".to_string(),
                binary: Some("cursor".to_string()),
                fingerprint: crate::scan::Fingerprint::default(),
            },
        ];
        s.tick(&installs);
        assert!(!s.last_tick.is_empty());

        let (new_s, changed) = s.reconcile(&installs);
        // Fingerprints are identical (both default), so no paths should be marked as changed.
        assert_eq!(changed.len(), 0);
        assert!(new_s.changed_since_tick.is_empty());
    }

    #[test]
    fn reconcile_detects_removals() {
        let mut s = ScanState::new();
        let installs_a = vec![Install {
            path: PathBuf::from("/tmp/a"),
            ..Install::default()
        }];
        s.tick(&installs_a);

        let installs_b = vec![];
        let (_new_s, changed) = s.reconcile(&installs_b);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0], PathBuf::from("/tmp/a"));
        // last_tick still contains the removed path from the initial tick;
        // the test just verifies removal was detected.
    }

    #[test]
    fn orchestrate_cold_and_resume() {
        let home = std::env::temp_dir().join("agenthound-cold-test");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("bin")).unwrap();
        // One artifact of our own: scanning no longer invents an install per file in
        // `/usr/bin`, so an empty home would make this test machine-dependent.
        fs::write(home.join("bin/claude"), b"#!/bin/sh\n").unwrap();

        // cold scan
        let (installed, state) = orchestrate(&home, false, true, false).unwrap();
        assert!(!installed.is_empty());
        assert!(state.last_cold.is_some());

        // resume: should not re-scan everything from scratch
        let (_installed2, state2) = orchestrate(&home, false, false, true).unwrap();
        // installed2 may differ but state2 has last_cold still set
        assert!(state2.last_cold.is_some());
    }

    #[test]
    fn posture_collect_resume_keeps_every_family() {
        let home = std::env::temp_dir().join("agenthound-posture-collect-resume");
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("bin")).unwrap();
        fs::write(home.join("bin/claude"), b"#!/bin/sh\n").unwrap();
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(
            home.join(".claude/settings.json"),
            br#"{"permissions":{"defaultMode":"bypassPermissions","deny":[]}}"#,
        )
        .unwrap();

        let (_installed, cold) = orchestrate(&home, false, true, false).unwrap();
        // 15 (YOLO mode) + 10 (no `.env` deny rule): a real read, not the old `ok 0`.
        let cold_report = cold.report.expect("a cold scan persists a report");
        assert_eq!(cold_report.render(), "review 25");

        // Resume with nothing changed: the report must still describe the family. A report built
        // from the changed-only list would collapse to `ok 0` here.
        let (_installed, resumed) = orchestrate(&home, false, false, true).unwrap();
        let resumed_report = resumed.report.expect("a resume keeps the report");
        assert_eq!(resumed_report.render(), "review 25");
    }
}
