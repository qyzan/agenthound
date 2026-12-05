//! T-160: `agenthoundd --help`/`--version` answer and exit without starting the monitor, and an
//! unknown flag is refused by name.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-cli-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The binary with every path redirected into `dir`, so a run that ignored the flag would still
/// not touch the real home or data directory.
fn command(dir: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_agenthoundd"));
    command
        .env("HOME", dir.join("home"))
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("AGENTHOUNDD_SOCKET", dir.join("daemon.sock"))
        .env_remove("AGENTHOUNDD_RUN_MS")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// Wait up to `limit`; a monitor that started instead of answering would never return.
fn output_within(command: &mut Command, limit: Duration) -> (Output, Duration) {
    let started = Instant::now();
    let mut child = command.spawn().expect("spawn agenthoundd");
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            panic!("agenthoundd did not exit within {limit:?}: it started the monitor");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut stdout = String::new();
    let mut stderr = String::new();
    child
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut stdout)
        .expect("read stdout");
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    (
        Output {
            status,
            stdout: stdout.into_bytes(),
            stderr: stderr.into_bytes(),
        },
        started.elapsed(),
    )
}

/// Positive: `--help` prints usage and exits 0 within a second, binding no socket.
#[test]
fn cli_args_help_answers_without_starting_the_monitor() {
    let dir = temp_dir("help");
    let (output, elapsed) = output_within(command(&dir).arg("--help"), Duration::from_secs(5));

    assert!(output.status.success(), "--help must exit 0: {output:?}");
    assert!(
        elapsed < Duration::from_secs(1),
        "--help took {elapsed:?}, so something started"
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("Usage") && text.contains("agenthoundd"),
        "--help prints usage for the binary: {text}"
    );
    assert!(
        !dir.join("daemon.sock").exists(),
        "no socket may be bound by --help"
    );
    assert!(
        !dir.join("data").exists(),
        "no store may be opened by --help: {:?}",
        dir.join("data")
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Positive: `--version` prints the crate version and exits 0.
#[test]
fn cli_args_version_answers_without_starting_the_monitor() {
    let dir = temp_dir("version");
    let (output, _elapsed) = output_within(command(&dir).arg("--version"), Duration::from_secs(5));

    assert!(output.status.success(), "--version must exit 0: {output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.starts_with("agenthoundd "),
        "--version names the binary: {text}"
    );
    assert!(
        !dir.join("daemon.sock").exists(),
        "no socket may be bound by --version"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: an unknown flag exits nonzero and names itself.
#[test]
fn cli_args_unknown_flag_is_refused() {
    let dir = temp_dir("bogus");
    let (output, _elapsed) = output_within(command(&dir).arg("--bogus"), Duration::from_secs(5));

    assert!(
        !output.status.success(),
        "an unknown flag must not start the monitor: {output:?}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("--bogus"),
        "the refusal names the flag: {stderr}"
    );
    assert!(
        !dir.join("daemon.sock").exists(),
        "no socket may be bound by a refused flag"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
