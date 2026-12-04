//! T-128: the run loop puts sensor observations into the store.
//! T-129: the detector turns a stored event into an envelope in the alert file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agenthound_core::Store;
use daemon::{RunConfig, run};
use detect::parse_rule;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-runtime-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn config(dir: &Path, watch_dirs: Vec<PathBuf>) -> RunConfig {
    RunConfig {
        store_path: dir.join("events.db"),
        alert_path: dir.join("alerts.jsonl"),
        watch_dirs,
        rules: Vec::new(),
        socket_path: None,
        run_for: Some(Duration::from_millis(600)),
    }
}

/// A rule that fires on an event the file sensor really emits.
fn file_write_rule() -> detect::ParsedRule {
    parse_rule(
        "id: TEST-DETECT-001\ntitle: an agent config file was written\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: file.write\nscore: 70\n",
    )
    .expect("the test rule parses")
}

/// Positive: a file the sensor sees becomes one row in the store.
#[test]
fn runtime_ingest_a_file_event_reaches_the_store() {
    let dir = temp_dir("ingest");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let config = config(&dir, vec![watch]);
    let report = run(&config).expect("the loop must ingest a file event");
    assert!(report.appended >= 1, "no event was appended");

    let store = Store::open(&config.store_path).expect("store");
    let rows = store.count().expect("count");
    assert!(rows >= 1, "the store is empty after a run: {rows}");

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a stored event that fires a rule becomes one envelope in the file sink, carrying
/// the evidence ids and the path the alert is about.
#[test]
fn runtime_detect_a_matching_event_reaches_the_alert_file() {
    let dir = temp_dir("detect");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let mut config = config(&dir, vec![watch]);
    config.rules = vec![file_write_rule()];

    let report = run(&config).expect("the loop must detect the file event");
    assert!(report.appended >= 1, "no event was appended");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    let line = text.lines().next().expect("one envelope per finding");
    let envelope: serde_yaml::Value = serde_yaml::from_str(line).expect("the envelope is JSON");
    assert_eq!(envelope["rule"]["id"].as_str(), Some("TEST-DETECT-001"));
    assert_eq!(envelope["severity"].as_str(), Some("High"));
    assert_eq!(envelope["schema"].as_str(), Some("agenthound.alert/v1"));
    let evidence = envelope["evidence"]
        .as_sequence()
        .expect("the envelope cites evidence ids");
    assert!(!evidence.is_empty(), "a finding must cite its events");
    assert!(
        envelope["subject"]["value"]
            .as_str()
            .unwrap_or_default()
            .ends_with(".env"),
        "subject should be the watched path: {:?}",
        envelope["subject"]["value"]
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: events that fire nothing write no envelope, so the alert file stays empty.
#[test]
fn runtime_detect_no_finding_writes_no_envelope() {
    let dir = temp_dir("detect-none");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let mut config = config(&dir, vec![watch]);
    // The daemon emits no net events, so this rule cannot fire.
    config.rules = vec![
        parse_rule(
            "id: TEST-DETECT-002\ntitle: egress\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: net.egress\nscore: 70\n",
        )
        .expect("the test rule parses"),
    ];

    let report = run(&config).expect("the loop runs without a finding");
    assert!(report.appended >= 1, "the loop still ingested events");

    let written = fs::read_to_string(&config.alert_path).unwrap_or_default();
    assert!(
        written.is_empty(),
        "no finding may produce an envelope: {written}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a store path under a regular file cannot open, and the error names that path
/// instead of reporting a silent success.
#[test]
fn runtime_ingest_bad_store_path_exits_nonzero() {
    let dir = temp_dir("bad-store");
    let blocker = dir.join("blocked");
    fs::write(&blocker, "not a directory").unwrap();

    let config = RunConfig {
        store_path: blocker.join("events.db"),
        alert_path: dir.join("alerts.jsonl"),
        watch_dirs: Vec::new(),
        rules: Vec::new(),
        socket_path: None,
        run_for: Some(Duration::from_millis(100)),
    };

    let error = run(&config).expect_err("a store path under a file cannot open");
    let message = error.to_string();
    assert!(
        message.contains("blocked"),
        "the error must name the path: {message}"
    );

    let _ = fs::remove_dir_all(&dir);
}
