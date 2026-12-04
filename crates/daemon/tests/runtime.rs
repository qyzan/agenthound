//! T-128: the run loop puts sensor observations into the store.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use agenthound_core::Store;
use daemon::{RunConfig, run};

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
        socket_path: None,
        run_for: Some(Duration::from_millis(600)),
    }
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
