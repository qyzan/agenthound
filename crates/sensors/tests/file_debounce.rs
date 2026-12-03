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
    assert_eq!(first.secret_class, SecretClass::Secret);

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

/// Positive: `.env` is `Secret`, and Secret keeps the evidence retention, not the raw tier.
#[test]
fn file_classify_env_as_secret() {
    for path in [".env", ".env.local", ".env.production"] {
        let class = classify_file(&PathBuf::from("/home/user/project").join(path));
        assert_eq!(class, SecretClass::Secret, "{path} must be Secret");
    }
    assert_eq!(
        SecretClass::Secret.retention(),
        Duration::from_secs(30 * 24 * 3600),
        "a secret read is evidence, not a 24 h raw event"
    );
    assert_eq!(
        SecretClass::Raw.retention(),
        Duration::from_secs(24 * 3600),
        "plain path reads stay on the 24 h tier"
    );
}

/// Credentials are secrets even inside an agent's config directory.
#[test]
fn file_classify_credentials_as_secret() {
    for path in [
        "/home/user/.claude/.credentials.json",
        "/home/user/.codex/auth.json",
        "/home/user/.ssh/id_ed25519",
        "/home/user/server.pem",
        "/home/user/.npmrc",
    ] {
        assert_eq!(
            classify_file(&PathBuf::from(path)),
            SecretClass::Secret,
            "{path} must be Secret"
        );
    }
}

/// A recognised agent config file is D1.
#[test]
fn file_classify_agent_config_as_d1() {
    for path in [
        "/home/user/.claude/settings.json",
        "/home/user/.codex/config.toml",
        "/home/user/.gemini/settings.json",
        "/home/user/.cursor/mcp.json",
        "/home/user/.aider.conf.yml",
    ] {
        assert_eq!(
            classify_file(&PathBuf::from(path)),
            SecretClass::D1,
            "{path} is an agent config"
        );
    }
}

/// Negative: a generic `.json` is not promoted to D1 — it is a plain path read.
#[test]
fn file_classify_generic_json_is_not_d1() {
    for path in [
        "/home/user/project/package.json",
        "/home/user/config/settings.json",
        "/home/user/data/notes.json",
        "/home/user/random.txt",
    ] {
        let class = classify_file(&PathBuf::from(path));
        assert_ne!(class, SecretClass::D1, "{path} must not be D1");
        assert_eq!(
            class,
            SecretClass::Raw,
            "{path} is a plain read of a non-secret path"
        );
    }
}
