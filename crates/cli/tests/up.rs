//! T-131: `agenthound up --headless` is the command `contrib/agenthound.service` names.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agenthound_core::ipc::Request;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-cli-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A CLI invocation with every path pointed at the fixture directory, so no real home, config
/// or data directory is touched.
fn command(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agenthound"));
    command
        .env("HOME", dir.join("home"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("AGENTHOUNDD_RUN_MS", "1500")
        .env_remove("AGENTHOUNDD_SOCKET")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn wait_for_token(socket: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(token) = agenthound_core::ipc::read_token(socket) {
            return token;
        }
        assert!(
            Instant::now() < deadline,
            "`up` never published a token at {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn wait_for_exit(mut child: Child) -> std::process::Output {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(Some(_)) = child.try_wait() {
            return child.wait_with_output().expect("collect output");
        }
        assert!(Instant::now() < deadline, "`up` never exited");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Positive: `up --headless` serves its socket and leaves it removed.
#[test]
fn up_headless_answers_on_its_socket() {
    let dir = temp_dir("up");
    fs::create_dir_all(dir.join("home")).unwrap();
    let socket = dir.join("daemon.sock");

    let child = command(&dir)
        .arg("up")
        .arg("--headless")
        .arg("--socket")
        .arg(&socket)
        .spawn()
        .expect("spawn agenthound up");

    let token = wait_for_token(&socket);
    let response = agenthound_core::ipc::request(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token),
            args: None,
        },
    )
    .expect("the daemon answers status.get");
    assert!(response.ok, "status.get failed: {response:?}");

    let output = wait_for_exit(child);
    assert!(
        output.status.success(),
        "`up` failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!socket.exists(), "the socket must be gone after shutdown");

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a socket path that cannot bind exits nonzero and names that path.
#[test]
fn up_headless_fails_when_the_socket_cannot_bind() {
    let dir = temp_dir("up-blocked");
    let blocker = dir.join("blocked");
    fs::write(&blocker, "not a directory").unwrap();
    let socket = blocker.join("daemon.sock");

    let output = command(&dir)
        .arg("up")
        .arg("--headless")
        .arg("--socket")
        .arg(&socket)
        .output()
        .expect("run agenthound up");
    assert!(
        !output.status.success(),
        "a binding failure must exit nonzero"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("blocked"),
        "the error must name the socket path: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: `up` without `--headless` is refused, not silently started without a UI.
#[test]
fn up_without_headless_is_refused() {
    let dir = temp_dir("up-no-headless");
    let output = command(&dir).arg("up").output().expect("run agenthound up");
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--headless"),
        "the refusal must name the flag: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A settings file declaring one remote sink (`docs/alerting.md` §10).
///
/// The URL is the discard port: the run in this test produces no finding, so nothing is posted,
/// but the name has to be configured for the sink to be accepted.
fn write_webhook_config(dir: &Path) {
    let path = dir.join("config").join("agenthound").join("config.toml");
    fs::create_dir_all(path.parent().expect("config dir")).unwrap();
    fs::write(
        &path,
        "[[alerts.sinks]]\ntype = \"webhook\"\nurl = \"http://127.0.0.1:9/agenthound\"\n",
    )
    .expect("write settings");
}

/// Positive: `--sink` names the run loop now drives (`file`, `webhook`, …) are accepted, and the
/// loop serves as usual.
#[test]
fn up_sink_accepts_remote_names() {
    let dir = temp_dir("up-sink");
    fs::create_dir_all(dir.join("home")).unwrap();
    write_webhook_config(&dir);
    let socket = dir.join("daemon.sock");

    let child = command(&dir)
        .arg("up")
        .arg("--headless")
        .arg("--socket")
        .arg(&socket)
        .arg("--sink")
        .arg("file,webhook")
        .spawn()
        .expect("spawn agenthound up");

    let token = wait_for_token(&socket);
    let response = agenthound_core::ipc::request(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token),
            args: None,
        },
    )
    .expect("the daemon answers status.get");
    assert!(response.ok, "status.get failed: {response:?}");

    let output = wait_for_exit(child);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "`up --sink` failed: {stderr}");
    assert!(
        !stderr.contains("not wired"),
        "a configured remote sink must not be refused: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: an unknown sink name exits nonzero and names the offending sink.
#[test]
fn up_sink_unknown_name_exits_nonzero() {
    let dir = temp_dir("up-sink-unknown");
    let output = command(&dir)
        .arg("up")
        .arg("--headless")
        .arg("--socket")
        .arg(dir.join("daemon.sock"))
        .arg("--sink")
        .arg("mastodon")
        .output()
        .expect("run agenthound up");

    assert!(
        !output.status.success(),
        "an unknown sink must exit nonzero"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("mastodon"),
        "the refusal must name the sink: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// T-194: `up --no-egress` cuts every remote sink and `status.get` says so; without the flag the
/// answer says egress is open.
#[test]
fn up_no_egress_flags_the_status_answer() {
    let dir = temp_dir("up-no-egress");
    fs::create_dir_all(dir.join("home")).unwrap();

    let run = |name: &str, cut: bool| {
        let socket = dir.join(format!("{name}.sock"));
        let mut command = command(&dir);
        command
            .arg("up")
            .arg("--headless")
            .arg("--socket")
            .arg(&socket);
        if cut {
            command.arg("--no-egress");
        }
        let child = command.spawn().expect("spawn agenthound up");
        let token = wait_for_token(&socket);
        let response = agenthound_core::ipc::request(
            &socket,
            &Request {
                method: "status.get".to_string(),
                token: Some(token),
                args: None,
            },
        )
        .expect("the daemon answers status.get");
        assert!(response.ok, "status.get failed: {response:?}");
        let output = wait_for_exit(child);
        assert!(
            output.status.success(),
            "`up` failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        response.result.expect("status result")["no_egress"]
            .as_bool()
            .expect("no_egress is a boolean")
    };

    assert!(!run("plain", false), "without the flag egress stays open");
    assert!(run("cut", true), "`--no-egress` must cut egress");

    let _ = fs::remove_dir_all(&dir);
}
