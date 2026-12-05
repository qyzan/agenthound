//! T-158: the file and config sensors watch directories with inotify instead of polling, and a
//! rename-over is still seen because the watch is on the directory, not the inode.

use sensors::{ConfigLeafEvent, SensorConfig, SensorFile};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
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

/// The inotify tests measure thread wakeups in one process, so they run one at a time: a
/// parallel test's watcher would add switches to the same counters and hide a regression
/// (T-184). Poisoning is ignored because a failed test says so itself.
static SERIAL: Mutex<()> = Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Positive: a write and a rename-over each produce one event, with nothing in between.
#[test]
fn inotify_write_and_rename_over_each_report_once() {
    let _serial = serial();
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
    let _serial = serial();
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
    let _serial = serial();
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
    let _serial = serial();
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
    let _serial = serial();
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

/// The config sensor thread's tid, waited for.
fn config_thread_tid(sensor: &SensorConfig) -> i32 {
    for _ in 0..200 {
        let tid = sensor.thread_id();
        if tid != 0 {
            return tid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the config sensor thread never recorded its tid");
}

/// The `notify` watcher threads in this process. `notify` names its thread
/// `notify-rs inotify`; `/proc/self/task/<tid>/comm` truncates it to 15 bytes.
fn notify_watcher_tids() -> Vec<i32> {
    let mut tids = Vec::new();
    let Ok(tasks) = fs::read_dir("/proc/self/task") else {
        return tids;
    };
    for task in tasks.flatten() {
        let Ok(tid) = task.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let comm = fs::read_to_string(task.path().join("comm")).unwrap_or_default();
        if comm.trim_start().starts_with("notify-rs") {
            tids.push(tid);
        }
    }
    tids
}

fn wait_for_new_notify_watcher(existing: &[i32]) -> i32 {
    for _ in 0..200 {
        if let Some(tid) = notify_watcher_tids()
            .into_iter()
            .find(|tid| !existing.contains(tid))
        {
            return tid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("no notify watcher thread appeared");
}

/// Negative (audit NEW-9): the config sensor's own read of `settings.json` is an `Access`
/// event, and forwarding it re-armed the 200 ms window forever — the file was read 5 times a
/// second and the shared directory watcher woke with it. With access events dropped, the
/// sensor thread and its notify thread both stay asleep on an untouched file.
#[test]
fn inotify_config_sensor_on_settings_json_stays_quiet() {
    let _serial = serial();
    let dir = temp_dir("config-quiet");
    let file = dir.join("settings.json");
    fs::write(&file, "{\"env\":{\"DISABLE_TELEMETRY\":0}}\n").unwrap();

    // A previous test's watcher may still be shutting down; measure only the one this test starts.
    for _ in 0..200 {
        if notify_watcher_tids().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let existing = notify_watcher_tids();

    let (tx, rx) = mpsc::channel::<ConfigLeafEvent>();
    let mut sensor = SensorConfig::new(vec![file.clone()], tx);
    sensor.start();
    let sensor_tid = config_thread_tid(&sensor);
    let notify_tid = wait_for_new_notify_watcher(&existing);

    let sensor_before = context_switches(sensor_tid);
    let notify_before = context_switches(notify_tid);
    std::thread::sleep(Duration::from_secs(5));
    let sensor_wakes = context_switches(sensor_tid).saturating_sub(sensor_before);
    let notify_wakes = context_switches(notify_tid).saturating_sub(notify_before);

    assert!(
        sensor_wakes <= 2,
        "the config sensor woke {sensor_wakes} times in 5 s on an untouched settings.json"
    );
    assert!(
        notify_wakes <= 2,
        "the notify watcher woke {notify_wakes} times in 5 s on an untouched settings.json"
    );
    assert!(
        rx.recv_timeout(Duration::from_millis(100)).is_err(),
        "an untouched settings.json is not a change"
    );
    assert!(sensor.is_running(), "the sensor is still watching");

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}
