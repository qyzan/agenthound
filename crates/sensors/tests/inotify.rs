//! T-158: the file and config sensors watch directories with inotify instead of polling, and a
//! rename-over is still seen because the watch is on the directory, not the inode.

use sensors::{ConfigLeafEvent, SensorConfig, SensorFile};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::Duration;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-inotify-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// Positive: a write and a rename-over each produce one event, with nothing in between.
#[test]
fn inotify_write_and_rename_over_each_report_once() {
    let dir = temp_dir("write-rename");
    let outside = temp_dir("outside");
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorFile::new(dir.clone(), tx);
    sensor.start();

    let file = dir.join("settings.json");
    fs::write(&file, "{\"a\":1}\n").unwrap();
    let written = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the write must be reported");
    assert_eq!(written.path, file, "the write names the path");

    // Rename-over: a new inode takes the watched path. A per-file watch would have died here.
    // Outside the debounce window, so the replacement is not folded into the write.
    std::thread::sleep(Duration::from_millis(260));
    let staged = outside.join("settings.json");
    fs::write(&staged, "{\"a\":2}\n").unwrap();
    fs::rename(&staged, &file).unwrap();
    let replaced = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the rename-over must be reported");
    assert_eq!(replaced.path, file, "the rename-over names the path");

    assert!(
        rx.recv_timeout(Duration::from_millis(400)).is_err(),
        "a write and a rename-over are one event each, not one per tick"
    );

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&outside);
}

/// Negative: an untouched directory wakes nothing for five seconds.
#[test]
fn inotify_untouched_directory_stays_quiet() {
    let dir = temp_dir("quiet");
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorFile::new(dir.clone(), tx);
    sensor.start();

    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_err(),
        "no event may arrive on an untouched directory"
    );
    assert!(sensor.is_running(), "the sensor is still watching");

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a watched settings file reports its changed leaf when it is rewritten.
#[test]
fn inotify_config_change_reports_the_leaf() {
    let dir = temp_dir("config");
    let file = dir.join("settings.json");
    fs::write(&file, "{\"env\":{\"DISABLE_TELEMETRY\":0}}\n").unwrap();

    let (tx, rx) = mpsc::channel::<ConfigLeafEvent>();
    let mut sensor = SensorConfig::new(vec![file.clone()], tx);
    sensor.start();

    assert!(
        rx.recv_timeout(Duration::from_millis(400)).is_err(),
        "the first read is a baseline, not a change"
    );

    fs::write(&file, "{\"env\":{\"DISABLE_TELEMETRY\":1}}\n").unwrap();
    let event = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the change must be reported");
    assert_eq!(event.path, file);
    assert_eq!(event.key, "env.DISABLE_TELEMETRY");
    assert_eq!(event.old, "0");
    assert_eq!(event.new, "1");

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}

/// The watcher thread's tid, waited for: the thread records it once its watch is installed.
fn watcher_tid(sensor: &SensorFile) -> i32 {
    for _ in 0..200 {
        let tid = sensor.thread_id();
        if tid != 0 {
            return tid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the watcher thread never recorded its tid");
}

/// The thread's own context switches, from the kernel's counters.
fn context_switches(tid: i32) -> u64 {
    let status = fs::read_to_string(format!("/proc/self/task/{tid}/status"))
        .expect("the watcher thread's /status");
    ["voluntary_ctxt_switches", "nonvoluntary_ctxt_switches"]
        .iter()
        .map(|key| {
            status
                .lines()
                .find(|line| line.starts_with(key))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|count| count.parse().ok())
                .unwrap_or(0)
        })
        .sum()
}

/// Negative: the watcher sleeps on the channel instead of waking ten times a second. A 100 ms
/// `recv_timeout` only to notice `running == false` measured 10.00 switches/s per thread on an
/// idle daemon (T-182).
#[test]
fn inotify_untouched_directory_does_not_wake_the_thread() {
    let dir = temp_dir("sleeps");
    let (tx, _rx) = mpsc::channel();
    let mut sensor = SensorFile::new(dir.clone(), tx);
    sensor.start();

    let tid = watcher_tid(&sensor);
    let before = context_switches(tid);
    std::thread::sleep(Duration::from_secs(5));
    let after = context_switches(tid);
    assert!(
        after.saturating_sub(before) <= 2,
        "the watcher woke {} times in 5 s on an untouched directory",
        after.saturating_sub(before)
    );

    // Stopping must not wait for the next file: `stop` wakes the parked thread.
    let stopping = std::time::Instant::now();
    sensor.stop();
    assert!(
        stopping.elapsed() < Duration::from_secs(1),
        "stop took {:?}",
        stopping.elapsed()
    );
    assert!(!sensor.is_running());

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: blocking on the channel still reports a write promptly.
#[test]
fn inotify_write_is_reported_within_300_ms_and_stop_returns() {
    let dir = temp_dir("prompt");
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorFile::new(dir.clone(), tx);
    sensor.start();
    let _ = watcher_tid(&sensor);

    let file = dir.join("settings.json");
    fs::write(&file, "{\"a\":1}\n").unwrap();
    let event = rx
        .recv_timeout(Duration::from_millis(300))
        .expect("a write must be reported within 300 ms");
    assert_eq!(event.path, file);

    let stopping = std::time::Instant::now();
    sensor.stop();
    assert!(
        stopping.elapsed() < Duration::from_secs(1),
        "stop took {:?}",
        stopping.elapsed()
    );

    let _ = fs::remove_dir_all(&dir);
}
