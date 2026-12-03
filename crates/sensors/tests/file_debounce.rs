use sensors::{FileEvent, PathDebounce, SecretClass, SensorFile, classify_file};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-file-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn collect(rx: &mpsc::Receiver<FileEvent>, window: Duration) -> Vec<FileEvent> {
    let deadline = Instant::now() + window;
    let mut events = Vec::new();
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(event) => events.push(event),
            Err(_) => break,
        }
    }
    events
}

fn start_watching(dir: &Path) -> (SensorFile, mpsc::Receiver<FileEvent>) {
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorFile::new(dir.to_path_buf(), tx);
    sensor.start();
    (sensor, rx)
}

/// Positive: one write is one event, not one per tick.
#[test]
fn file_one_write_is_one_event() {
    let dir = temp_dir("one-write");
    let secret = dir.join(".env");
    fs::write(&secret, "KEY=1\n").unwrap();

    let (mut sensor, rx) = start_watching(&dir);
    let first = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the write must be reported");
    assert_eq!(first.path, secret);
    assert_eq!(first.secret_class, SecretClass::Raw);

    // The audit saw one file reported 11 times in 0.9 s; an unchanged file must stay quiet.
    let extra = collect(&rx, Duration::from_millis(900));
    assert!(
        extra.is_empty(),
        "one write is one event, but {} more arrived: {extra:?}",
        extra.len()
    );

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: writes inside the 200 ms window collapse into the one event already sent, and a
/// later write is reported again only after the window.
#[test]
fn file_write_burst_within_the_debounce_is_one_event() {
    let dir = temp_dir("burst");
    let secret = dir.join(".env");
    fs::write(&secret, "KEY=0\n").unwrap();

    let (mut sensor, rx) = start_watching(&dir);
    assert_eq!(sensor.interval_ms(), 200);
    let first = rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the initial write must be reported");
    assert_eq!(first.path, secret);

    // Five rewrites inside the 200 ms window: same path, changed contents.
    let burst = Instant::now();
    for i in 1..=5 {
        fs::write(&secret, format!("KEY={i}\n")).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        burst.elapsed() < Duration::from_millis(200),
        "the burst must stay inside the debounce window, took {:?}",
        burst.elapsed()
    );

    let during = collect(&rx, Duration::from_millis(400));
    assert!(
        during.is_empty(),
        "writes inside the 200 ms window must not add events: {during:?}"
    );

    // Teeth: the same file is still watched, so a write after the window is reported again.
    std::thread::sleep(Duration::from_millis(300));
    fs::write(&secret, "KEY=after\n").unwrap();
    let after = collect(&rx, Duration::from_millis(800));
    assert_eq!(
        after.len(),
        1,
        "a write after the window is one new event: {after:?}"
    );
    assert_eq!(after[0].path, secret);

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn file_debounce_interval_is_200ms() {
    let mut debounce = PathDebounce::new(200);
    assert!(debounce.should_report());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!debounce.should_report());
    std::thread::sleep(Duration::from_millis(150));
    assert!(debounce.should_report());
}

#[test]
fn file_classify_env_as_raw() {
    let path = PathBuf::from("/home/user/.env");
    assert_eq!(classify_file(&path), SecretClass::Raw);
}

#[test]
fn file_classify_config_as_d1() {
    let path = PathBuf::from("/home/user/config/settings.json");
    assert_eq!(classify_file(&path), SecretClass::D1);
}

#[test]
fn file_classify_unknown_as_incident() {
    let path = PathBuf::from("/home/user/random.txt");
    assert_eq!(classify_file(&path), SecretClass::Incident);
}
