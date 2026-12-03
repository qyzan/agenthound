//! T-027 / T-112: idle budget measured against a live daemon.
//!
//! The daemon binds its IPC socket when it is ready and keeps it until it exits, so the test
//! waits (bounded) for that socket, samples `/proc/<pid>/status` for a few seconds, and fails
//! if the process dies before the window ends — a dead process has no RSS, and reading 0.0 MB
//! would pass the budget by accident.
//!
//! Run with: cargo test -p daemon --test idle_budget -- --nocapture

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// One RSS sample every 200 ms for 3 s — the IDLE budget is a steady-state number.
const SAMPLE_EVERY: Duration = Duration::from_millis(200);
const WINDOW: Duration = Duration::from_secs(3);
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_SAMPLES: usize = 10;
const MAX_RSS_MB: f64 = 60.0;

#[derive(Debug)]
struct Measurement {
    max_rss_mb: f64,
    samples: usize,
}

/// Positive: a live daemon exposes its socket, stays up for the window, and has a real RSS
/// inside the 60 MB IDLE budget.
#[test]
fn idle_budget_measures_a_live_daemon() {
    let dir = temp_dir();
    let socket = dir.join("daemon.sock");
    let data = dir.join("data");
    fs::create_dir_all(&data).expect("temp data dir");
    let log_path = dir.join("stderr.txt");
    let log = fs::File::create(&log_path).expect("stderr file");

    let mut child = Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("AGENTHOUNDD_SOCKET", &socket)
        // Outlive the measurement window; the skeleton's default is 2 s.
        .env("AGENTHOUNDD_RUN_MS", "8000")
        .env("XDG_DATA_HOME", &data)
        .env("HOME", &dir)
        .stderr(Stdio::from(log))
        .spawn()
        .expect("failed to spawn agenthoundd");
    let pid = child.id();
    println!("idle_budget: daemon pid={pid} socket={}", socket.display());

    if let Err(error) = wait_until_ready(&mut child, &socket, READY_TIMEOUT) {
        let _ = child.kill();
        let _ = child.wait();
        panic!(
            "daemon never became ready: {error}\nstderr:\n{}",
            fs::read_to_string(&log_path).unwrap_or_default()
        );
    }
    println!("idle_budget: socket ready, sampling for {WINDOW:?}");

    let measured = sample_window(&mut child, WINDOW);
    let stderr_text = fs::read_to_string(&log_path).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();

    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => panic!("measurement failed: {error}\nstderr:\n{stderr_text}"),
    };

    println!(
        "idle_budget: {} samples, max RSS {:.1} MB (< {MAX_RSS_MB:.0} MB)",
        measured.samples, measured.max_rss_mb
    );

    assert!(
        measured.samples >= MIN_SAMPLES,
        "expected at least {MIN_SAMPLES} samples over {WINDOW:?}, took {}",
        measured.samples
    );
    assert!(
        measured.max_rss_mb > 0.0,
        "a live daemon must have a measurable RSS; 0.0 MB means the harness read a dead process"
    );
    assert!(
        measured.max_rss_mb <= MAX_RSS_MB,
        "max RSS {:.1} MB exceeds the {MAX_RSS_MB:.0} MB IDLE budget",
        measured.max_rss_mb
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: the harness must not pass when the process dies — neither before it is ready nor
/// inside the sampling window.
#[test]
fn idle_budget_fails_when_the_process_dies_early() {
    let dir = temp_dir();
    let never = dir.join("never.sock");

    let mut early = Command::new("sleep")
        .arg("0.1")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn a short-lived process");
    let ready = wait_until_ready(&mut early, &never, Duration::from_secs(2));
    let ready_error = ready.expect_err("a process that exits is never ready");
    println!("idle_budget: readiness failed as expected: {ready_error}");
    let _ = early.wait();

    let mut dying = Command::new("sleep")
        .arg("0.1")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn a short-lived process");
    let measured = sample_window(&mut dying, Duration::from_secs(1));
    let error = measured.expect_err("a process that exits mid-window must fail the measurement");
    assert!(
        error.contains("exited"),
        "the failure must name the early exit, got: {error}"
    );
    println!("idle_budget: measurement failed as expected: {error}");
    let _ = dying.wait();

    let _ = fs::remove_dir_all(&dir);
}

/// Wait (bounded) for the daemon's readiness socket, failing if the process leaves first.
fn wait_until_ready(child: &mut Child, socket: &Path, timeout: Duration) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!("the daemon exited before it was ready ({status})"));
        }
        if socket.exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Err(format!(
        "no ipc socket at {} after {timeout:?}",
        socket.display()
    ))
}

/// Sample RSS for `window`, failing if the process exits or never yields a sample.
fn sample_window(child: &mut Child, window: Duration) -> Result<Measurement, String> {
    let pid = child.id();
    let mut max_rss_mb = 0.0f64;
    let mut samples = 0usize;

    let start = Instant::now();
    while start.elapsed() < window {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!(
                "the daemon exited after {:?} ({status}), before the {:?} window ended",
                start.elapsed(),
                window
            ));
        }
        if let Some(rss_kb) = read_rss_kb(pid) {
            let rss_mb = rss_kb as f64 / 1024.0;
            max_rss_mb = max_rss_mb.max(rss_mb);
            samples += 1;
        }
        std::thread::sleep(SAMPLE_EVERY);
    }

    if samples == 0 {
        return Err(format!(
            "no /proc/{pid}/status sample was readable during the window"
        ));
    }
    Ok(Measurement {
        max_rss_mb,
        samples,
    })
}

fn temp_dir() -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-idle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

/// Read VmRSS (in kB) from /proc/<pid>/status on Linux.
fn read_rss_kb(pid: u32) -> Option<u64> {
    let contents = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}
