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
