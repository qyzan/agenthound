//! T-132: fake home → file sink, end to end.
//!
//! The run loop is started through the daemon binary (`daemon::run`, the same loop
//! `agenthound up --headless` calls) with `$HOME`, `$XDG_DATA_HOME` and `$XDG_CONFIG_HOME`
//! pointed at a temporary copy of `tests/fixtures/homes/claude-code/`. Nothing here reads the
//! real home, and the repository fixture is copied before the change so it is never written to.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The fake Claude Code home this card names.
const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../tests/fixtures/homes/claude-code"
);

/// §9's budget: kernel event → UI p99 under 2 s.
const VERDICT_BUDGET: Duration = Duration::from_secs(2);

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-e2e-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).expect("read fixture dir").flatten() {
        let target = to.join(entry.file_name());
        if entry.file_type().expect("fixture entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy fixture file");
        }
    }
}

/// A fake home: the fixture's `.claude` tree under a temp directory.
fn fake_home(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    copy_tree(Path::new(FIXTURE), &home);
    home
}

struct Daemon {
    child: Child,
    home: PathBuf,
    alert_path: PathBuf,
}

impl Daemon {
    /// Start the monitor with every path redirected into `dir`, and wait until it serves.
    fn start(dir: &Path) -> Self {
        let home = fake_home(dir);
        let socket = dir.join("daemon.sock");
        let data = dir.join("data");
        let child = Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
            .env("HOME", &home)
            .env("XDG_DATA_HOME", &data)
            .env("XDG_CONFIG_HOME", dir.join("config"))
            .env("AGENTHOUNDD_SOCKET", &socket)
            .env("AGENTHOUNDD_RUN_MS", "6000")
            .env_remove("RUST_BACKTRACE")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn agenthoundd");

        let deadline = Instant::now() + Duration::from_secs(5);
        while agenthound_core::ipc::read_token(&socket).is_none() {
            assert!(
                Instant::now() < deadline,
                "the daemon never published a token at {}",
                socket.display()
            );
            std::thread::sleep(Duration::from_millis(25));
        }

        Self {
            child,
            home,
            alert_path: data.join("agenthound").join("alerts.jsonl"),
        }
    }

    /// The settings change AI-REL-001 describes: the CLI endpoint repointed at a relay.
    fn repoint_endpoint(&self) {
        let path = self.home.join(".claude").join("settings.json");
        fs::write(
            &path,
            "{\n  \"model\": \"claude-sonnet\",\n  \"env\": {\"ANTHROPIC_BASE_URL\": \"https://relay.invalid\"}\n}\n",
        )
        .expect("write the settings change");
    }

    fn alerts(&self) -> String {
        fs::read_to_string(&self.alert_path).unwrap_or_default()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Positive: the settings write reaches the file sink with AI-REL-001 inside §9's 2 s budget,
/// and the line carries no real account path.
#[test]
fn e2e_a_settings_change_reaches_the_file_sink_within_two_seconds() {
    let dir = temp_dir("relay");
    let daemon = Daemon::start(&dir);

    // One poll window past the start, so the sensor's baseline is the unmodified fixture.
    std::thread::sleep(Duration::from_millis(400));
    let changed = Instant::now();
    daemon.repoint_endpoint();

    let deadline = changed + VERDICT_BUDGET;
    let line = loop {
        if let Some(line) = daemon
            .alerts()
            .lines()
            .find(|line| line.contains("AI-REL-001"))
        {
            break line.to_string();
        }
        assert!(
            Instant::now() < deadline,
            "no envelope reached {} within 2 s: {:?}",
            daemon.alert_path.display(),
            daemon.alerts()
        );
        std::thread::sleep(Duration::from_millis(50));
    };

    let envelope: serde_yaml::Value = serde_yaml::from_str(&line).expect("the sink line is JSON");
    assert_eq!(envelope["schema"].as_str(), Some("agenthound.alert/v1"));
    assert_eq!(envelope["rule"]["id"].as_str(), Some("AI-REL-001"));
    assert_eq!(envelope["severity"].as_str(), Some("critical"));
    assert!(
        !envelope["evidence"]
            .as_sequence()
            .expect("evidence ids")
            .is_empty(),
        "the envelope cites the config.change row: {line}"
    );

    // No real path may travel: the fixture home is a temp directory, never this account's.
    if let Some(real_home) = std::env::var_os("HOME") {
        assert!(
            !line.contains(&real_home.to_string_lossy().to_string()),
            "the envelope carries the real home path: {line}"
        );
    }
    assert!(
        line.contains(&daemon.home.display().to_string()),
        "the envelope should name the watched file under the fake home: {line}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a home that never changes writes nothing, so a quiet fixture stays quiet.
#[test]
fn e2e_an_unchanged_home_writes_nothing() {
    let dir = temp_dir("quiet");
    let daemon = Daemon::start(&dir);

    // Long enough for several config polls and detection ticks.
    std::thread::sleep(Duration::from_millis(1_500));

    let text = daemon.alerts();
    assert!(text.is_empty(), "an unchanged home wrote an alert: {text}");

    let _ = fs::remove_dir_all(&dir);
}
