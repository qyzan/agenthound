//! T-234: `prevent.wrapper` works as ADR-0012 says — *Install terminal wrapper* writes the shell
//! block and the PATH shim into a fake home, `agenthound run -- claude` starts the session marked
//! `proxied`, and *Remove* restores the file byte for byte.
//!
//! Every home here is an absolute temp path (short, so the socket stays under 108 bytes) with the
//! `.claude/settings.json` a real install has. The fake agent is a copy of the host shell named
//! `claude`, which is how the daemon's process sensor recognises a family (T-200).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agenthound_core::ipc::Request;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ah-w234-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A realistic home: Claude Code's settings file, so the registry knows one family, and a `bin/`
/// the test puts the fake agent in.
fn fake_home(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude").join("settings.json"),
        "{\n  \"model\": \"claude-sonnet-4-5\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(home.join("bin")).unwrap();
    home
}

/// The agent binary: a copy of the host shell named `claude`, so `comm` is the registered one.
fn fake_agent(home: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = home.join("bin").join("claude");
    fs::copy("/bin/bash", &path).expect("copy the host shell");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// Every CLI invocation points each path at the fixture, so no real home, config or data
/// directory is touched. `$SHELL` is bash: the block goes to `~/.bashrc`.
fn command(dir: &Path, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agenthound"));
    command
        .env("HOME", home)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("SHELL", "/bin/bash")
        .env("AGENTHOUNDD_SOCKET", dir.join("d.sock"))
        .env("PATH", format!("{}/bin:/usr/bin:/bin", home.display()))
        .env_remove("XDG_RUNTIME_DIR")
        .env_remove("ZDOTDIR")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// A daemon for the duration of one test: `up --headless` on this fixture's socket.
struct Daemon {
    child: Child,
    socket: PathBuf,
    dir: PathBuf,
}

impl Daemon {
    fn start(dir: &Path, home: &Path) -> Self {
        let socket = dir.join("d.sock");
        let child = command(dir, home)
            .env("AGENTHOUNDD_SOCKET", &socket)
            .env("AGENTHOUNDD_RUN_MS", "60000")
            .arg("up")
            .arg("--headless")
            .arg("--socket")
            .arg(&socket)
            .spawn()
            .expect("spawn agenthound up");
        let deadline = Instant::now() + Duration::from_secs(10);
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
            socket,
            dir: dir.to_path_buf(),
        }
    }

    fn call(&self, method: &str, args: serde_json::Value) -> serde_json::Value {
        let token = agenthound_core::ipc::read_token(&self.socket).expect("read the token");
        let answer = agenthound_core::ipc::request(
            &self.socket,
            &Request {
                method: method.to_string(),
                token: Some(token),
                args: Some(args),
            },
        )
        .expect("the daemon answers");
        assert!(answer.ok, "{method} failed: {answer:?}");
        answer.result.unwrap_or(serde_json::Value::Null)
    }

    /// The answers until `done` holds, or a failure naming what was on screen. The daemon pushes
    /// nothing for this list, so a poll is the honest client here.
    fn wait_for<F>(&self, what: &str, mut done: F) -> serde_json::Value
    where
        F: FnMut(&serde_json::Value) -> bool,
    {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let rows = self.call("sessions.list", serde_json::json!({}));
            if done(&rows) {
                return rows;
            }
            assert!(
                Instant::now() < deadline,
                "waited for {what}; sessions.list still says {rows}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn stop(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn session_rows(sessions: &serde_json::Value) -> Vec<serde_json::Value> {
    sessions.as_array().cloned().unwrap_or_default()
}

/// Positive: install writes the block and the shim, `run` starts the session marked `proxied`, and
/// remove restores the shell file byte for byte. Negative: an agent started outside the wrapper is
/// `direct`.
#[test]
fn wrapper_install_run_marks_proxied_and_remove_restores_bytes() {
    let dir = temp_dir("round-trip");
    let home = fake_home(&dir);
    let agent = fake_agent(&home);
    let bashrc = home.join(".bashrc");
    let original = b"alias ll='ls -l'\nexport EDITOR=vi\n".to_vec();
    fs::write(&bashrc, &original).unwrap();

    let daemon = Daemon::start(&dir, &home);

    // -- install --------------------------------------------------------------------------
    let output = command(&dir, &home)
        .arg("wrapper")
        .arg("install")
        .arg("--yes")
        .output()
        .expect("run agenthound wrapper install");
    assert!(
        output.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = fs::read_to_string(&bashrc).unwrap();
    assert!(text.contains("# >>> agenthound wrapper (managed, v1) >>>"));
    assert!(text.contains("claude() { agenthound run -- claude \"$@\"; }"));
    let shim = dir
        .join("data")
        .join("agenthound")
        .join("bin")
        .join("claude");
    assert!(
        shim.exists(),
        "the PATH shim was not written at {}",
        shim.display()
    );
    let status = daemon.call("wrapper.status", serde_json::json!({}));
    assert_eq!(status["installed"], true, "status must see its own install");

    // -- run: the session is `proxied` ----------------------------------------------------
    let pid_file = dir.join("child.pid");
    let mut wrapped = command(&dir, &home)
        .arg("run")
        .arg("--")
        .arg(&agent)
        .arg("-c")
        .arg(format!("echo $$ > {}; sleep 5", pid_file.display()))
        .spawn()
        .expect("spawn agenthound run");
    let sessions = daemon.wait_for("the wrapper's session", |rows| {
        rows.as_array()
            .map(|rows| rows.iter().any(|row| row["mode"] == "proxied"))
            .unwrap_or(false)
    });
    let proxied: Vec<serde_json::Value> = session_rows(&sessions)
        .into_iter()
        .filter(|row| row["mode"] == "proxied")
        .collect();
    assert_eq!(proxied.len(), 1, "exactly one proxied row: {sessions}");
    let row = &proxied[0];
    let child_pid: u64 = fs::read_to_string(&pid_file)
        .expect("the child wrote its pid")
        .trim()
        .parse()
        .expect("a pid");
    assert_eq!(
        row["mode"], "proxied",
        "the wrapper's session is proxied; sessions.list says {sessions}"
    );
    assert_eq!(row["source"], "wrapper");
    assert_eq!(row["family"], "claude-code");
    assert_eq!(
        row["pid"].as_u64(),
        Some(child_pid),
        "the row names the child, not the wrapper: {row}"
    );
    assert!(
        row["argv0"]
            .as_str()
            .unwrap_or_default()
            .ends_with("claude"),
        "argv0 names the binary: {row}"
    );

    // The child ran to completion and its row was closed with it.
    let status = wrapped.wait().expect("wait for the agent");
    assert!(status.success(), "the agent was killed: {status:?}");
    daemon.wait_for("the session to close", |rows| {
        rows.as_array()
            .map(|rows| {
                rows.iter()
                    .all(|row| row["pid"].as_u64() != Some(child_pid))
            })
            .unwrap_or(false)
    });

    // -- remove: byte for byte -------------------------------------------------------------
    let output = command(&dir, &home)
        .arg("wrapper")
        .arg("remove")
        .output()
        .expect("run agenthound wrapper remove");
    assert!(
        output.status.success(),
        "remove failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        fs::read(&bashrc).unwrap(),
        original,
        "remove must restore the shell file byte for byte"
    );
    assert!(!shim.exists(), "the shim must go with the block");
    let status = daemon.call("wrapper.status", serde_json::json!({}));
    assert_eq!(status["installed"], false);

    // -- the negative: an agent the wrapper did not start is `direct` ---------------------
    // Start the fake agent itself, not through `run`, and wait for the sensor to open its session.
    // A compound command, so `bash` stays the process and `sleep` is its child: an agent that
    // execs itself away is not an exec the sensor can see (ADR-0012 records the session, the
    // sensors still name the process).
    let mut loose = Command::new(&agent)
        .arg("-c")
        .arg("sleep 8; true")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn the agent directly");
    let rows = daemon.wait_for("a sensor session", |rows| {
        rows.as_array()
            .map(|rows| {
                rows.iter().any(|row| {
                    row["mode"] == "direct" && row["pid"].as_u64() == Some(loose.id() as u64)
                })
            })
            .unwrap_or(false)
    });
    let row = session_rows(&rows)
        .into_iter()
        .find(|row| row["mode"] == "direct" && row["pid"].as_u64() == Some(loose.id() as u64))
        .expect("a direct row for the agent the wrapper did not start");
    assert_eq!(row["source"], "sensor");
    assert_eq!(row["pid"].as_u64().unwrap() as u32, loose.id());
    let _ = loose.kill();
    let _ = loose.wait();

    daemon.stop();
}

/// Negative: without `--yes` nothing is written, and the refusal names the file it would edit.
#[test]
fn wrapper_install_without_confirmation_writes_nothing() {
    let dir = temp_dir("no-confirm");
    let home = fake_home(&dir);
    let _ = fake_agent(&home);
    let bashrc = home.join(".bashrc");
    let original = b"export EDITOR=vi\n".to_vec();
    fs::write(&bashrc, &original).unwrap();

    let daemon = Daemon::start(&dir, &home);
    let output = command(&dir, &home)
        .arg("wrapper")
        .arg("install")
        .output()
        .expect("run agenthound wrapper install");
    assert!(
        !output.status.success(),
        "an unconfirmed install must be refused"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("confirm") && stderr.contains(".bashrc"),
        "the refusal must ask for confirmation and name the file: {stderr}"
    );
    assert_eq!(fs::read(&bashrc).unwrap(), original);
    assert!(!dir.join("data").join("agenthound").join("bin").exists());
    daemon.stop();
}

/// Negative: `run` with no daemon refuses (exit 3) and starts nothing.
#[test]
fn wrapper_run_without_a_daemon_is_refused() {
    let dir = temp_dir("no-daemon");
    let home = fake_home(&dir);
    let agent = fake_agent(&home);
    let marker = dir.join("ran");

    let output = command(&dir, &home)
        .env("AGENTHOUNDD_SOCKET", dir.join("missing.sock"))
        .arg("run")
        .arg("--")
        .arg(&agent)
        .arg("-c")
        .arg(format!("touch {}", marker.display()))
        .output()
        .expect("run agenthound run");
    assert_eq!(
        output.status.code(),
        Some(3),
        "run without a daemon exits 3: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("agenthound up"),
        "the refusal must name the command that starts one: {stderr}"
    );
    assert!(!marker.exists(), "the agent must not run unrecorded");
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a shell file holding half of our markers is refused and left as it was.
#[test]
fn wrapper_install_refuses_a_foreign_marker() {
    let dir = temp_dir("foreign");
    let home = fake_home(&dir);
    let _ = fake_agent(&home);
    let bashrc = home.join(".bashrc");
    let text = "# <<< agenthound wrapper <<<\n".to_string();
    fs::write(&bashrc, &text).unwrap();

    let daemon = Daemon::start(&dir, &home);
    let output = command(&dir, &home)
        .arg("wrapper")
        .arg("install")
        .arg("--yes")
        .output()
        .expect("run agenthound wrapper install");
    assert!(!output.status.success(), "a foreign marker must be refused");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("marker"),
        "the refusal must say what it found: {stderr}"
    );
    assert_eq!(fs::read_to_string(&bashrc).unwrap(), text);
    daemon.stop();
}
