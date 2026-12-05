//! T-227: `docs/alerting.md` §8.1 — the audit file rotates at 10 MB and ages rotated files
//! once the newest alert in one is past §8's incident window.

use std::fs;
use std::path::{Path, PathBuf};

use alert::{
    AgentInfo, AlertEnvelope, Confidence, ENVELOPE_SCHEMA, FILE_KEEP_SECONDS, FileLimits, FileSink,
    MachineInfo, PrivacyLevel, RuleRef, Severity, SubjectInfo,
};

/// 2026-12-05T00:00:00Z: the wall clock these fixtures age against.
const NOW: i64 = 1_796_428_800;
const DAY: i64 = 86_400;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-file-rotate-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn envelope(alert_id: &str, created_at: &str) -> AlertEnvelope {
    AlertEnvelope {
        schema: ENVELOPE_SCHEMA.to_string(),
        alert_id: alert_id.to_string(),
        incident_id: format!("inc-{alert_id}"),
        created_at: created_at.to_string(),
        severity: Severity::Critical,
        score: 82,
        tier: "D2".to_string(),
        confidence: Confidence::Likely,
        rule: RuleRef {
            id: "AI-REL-001".to_string(),
            version: 1,
        },
        title: "AI CLI endpoint redirected away from the vendor".to_string(),
        agent: AgentInfo {
            family: "claude-code".to_string(),
            version: "2.1.4".to_string(),
            install: "/opt/anthropic/claude".to_string(),
            binary_hash: "-".to_string(),
        },
        subject: SubjectInfo {
            kind: "path".to_string(),
            value: "~/.claude/settings.json".to_string(),
            first_seen: created_at.to_string(),
            allowlisted: false,
        },
        evidence: vec!["ev-one".to_string()],
        actions: Vec::new(),
        privacy: PrivacyLevel::Minimal,
        machine: MachineInfo {
            host: "laptop-7".to_string(),
            os: "linux".to_string(),
            ah_version: "0.1.3".to_string(),
        },
    }
}

/// One line of the file, as stored, including its newline.
fn line_len() -> u64 {
    let json = serde_json::to_string(&envelope("alert-0", "2026-12-05T00:00:00Z")).unwrap();
    u64::try_from(json.len()).unwrap() + 1
}

/// The alert ids in one file, in the order they were written.
fn ids(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).expect("a JSON line");
            value["alert_id"].as_str().expect("an alert id").to_string()
        })
        .collect()
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .expect("the file exists")
        .permissions()
        .mode()
        & 0o777
}

/// Every file of one sink's set, oldest last: `.N`…`.1`, then the current file.
fn files_by_age(sink: &FileSink, highest: u32, current: &Path) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = (1..=highest)
        .rev()
        .map(|index| sink.rotated(index))
        .collect();
    all.push(current.to_path_buf());
    all
}

/// Positive: a write that crosses the limit leaves its own line in the file it moves away, so no
/// alert is lost and the next write starts a fresh file with mode `0600` (T-227, §8.1).
#[test]
fn file_sink_rotate_past_the_limit_keeps_every_alert() {
    let dir = temp_dir("limit");
    let path = dir.join("alerts.jsonl");
    // Room for two lines and no more: the second write of each pair crosses the limit.
    let limits = FileLimits {
        max_bytes: 2 * line_len() - 1,
        keep_seconds: FILE_KEEP_SECONDS,
    };
    let mut sink = FileSink::with_limits(&path, limits).expect("file sink");

    for index in 0..4u32 {
        sink.write_alert(&envelope(&format!("alert-{index}"), "2026-12-05T00:00:00Z"))
            .expect("write");
    }

    assert!(
        sink.rotated(1).exists(),
        "a file past the limit becomes alerts.jsonl.1"
    );
    assert_eq!(
        ids(&sink.rotated(1)),
        vec!["alert-2".to_string(), "alert-3".to_string()],
        "the rotated file holds what was written before it, including the line that crossed"
    );
    assert_eq!(
        ids(&sink.rotated(2)),
        vec!["alert-0".to_string(), "alert-1".to_string()],
        "the previous rotation stepped up to .2"
    );
    assert!(
        !path.exists(),
        "rotation moves the current file away; the next write creates it again"
    );

    sink.write_alert(&envelope("alert-4", "2026-12-05T00:00:00Z"))
        .expect("write");
    assert_eq!(
        ids(&path),
        vec!["alert-4".to_string()],
        "the current file starts over with the newest alert alone"
    );
    assert!(!sink.rotated(3).exists(), "no rotation without a crossing");

    // Nothing is lost and nothing is duplicated, oldest first.
    let mut seen: Vec<String> = Vec::new();
    for file in files_by_age(&sink, 2, &path) {
        seen.extend(ids(&file));
    }
    assert_eq!(
        seen,
        vec![
            "alert-0".to_string(),
            "alert-1".to_string(),
            "alert-2".to_string(),
            "alert-3".to_string(),
            "alert-4".to_string()
        ],
        "rotation preserves the order every alert was written in"
    );

    #[cfg(unix)]
    {
        assert_eq!(mode_of(&path), 0o600, "the current file keeps mode 0600");
        assert_eq!(
            mode_of(&sink.rotated(1)),
            0o600,
            "a rotated file keeps the mode it was renamed with"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// Positive and negative: aging deletes a rotated file whose newest alert is past the incident
/// window, keeps one with a younger alert, and never touches the current file (T-227, §8.1).
#[test]
fn file_sink_rotate_ages_rotated_files_only() {
    let dir = temp_dir("age");
    let path = dir.join("alerts.jsonl");
    let mut sink = FileSink::new(&path).expect("file sink");

    // 91 days before NOW, and 15 days before NOW: one past §8's 90-day incident window, one inside.
    fs::write(
        sink.rotated(1),
        format!(
            "{}\n",
            serde_json::to_string(&envelope("old", "2026-09-05T00:00:00Z")).unwrap()
        ),
    )
    .unwrap();
    fs::write(
        sink.rotated(2),
        format!(
            "{}\n",
            serde_json::to_string(&envelope("young", "2026-11-20T00:00:00Z")).unwrap()
        ),
    )
    .unwrap();
    // The current file holds only an old alert and must still survive.
    fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string(&envelope("current-old", "2026-09-05T00:00:00Z")).unwrap()
        ),
    )
    .unwrap();

    sink.sweep(NOW);

    assert!(
        !sink.rotated(1).exists(),
        "a rotated file whose newest alert is past the window is deleted"
    );
    assert_eq!(
        ids(&sink.rotated(2)),
        vec!["young".to_string()],
        "a rotated file with one alert inside the window stays"
    );
    assert_eq!(
        ids(&path),
        vec!["current-old".to_string()],
        "the current file is never deleted, however old its alerts are"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a sweep is a daily question, and it keeps what it cannot read (T-227, §8.1).
#[test]
fn file_sink_rotate_is_daily_and_keeps_doubt() {
    let dir = temp_dir("daily");
    let path = dir.join("alerts.jsonl");
    let mut sink = FileSink::new(&path).expect("file sink");

    // The first pass is the one a start-up makes.
    sink.sweep(NOW);

    // An aged file that appears afterwards waits for the next day, not for the next tick.
    fs::write(
        sink.rotated(1),
        format!(
            "{}\n",
            serde_json::to_string(&envelope("old", "2026-09-05T00:00:00Z")).unwrap()
        ),
    )
    .unwrap();
    sink.sweep(NOW + 60);
    assert!(
        sink.rotated(1).exists(),
        "a second sweep inside a day does nothing"
    );
    sink.sweep(NOW + DAY);
    assert!(
        !sink.rotated(1).exists(),
        "the next day's sweep takes the file"
    );

    // A last line that is not an alert is not evidence of age: the file stays.
    fs::write(sink.rotated(2), "not an alert\n").unwrap();
    sink.sweep(NOW + 2 * DAY);
    assert!(sink.rotated(2).exists(), "retention never deletes on doubt");

    let _ = fs::remove_dir_all(&dir);
}
