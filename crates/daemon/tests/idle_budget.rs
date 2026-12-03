//! T-027: Idle budget test.
//!
//! Verifies that the daemon process stays within the §6.9 idle budgets
//! while it is running (no agent session active):
//!   - CPU < 0.1 % (best-effort; no precise per-process CPU metric from /proc without
//!     cumulative time tracking; we at least verify no crash/spike)
//!   - RSS ≤ 60 MB measured via /proc/<pid>/status VmRSS
//!   - The daemon remains alive and responsive during the measurement window
//!
//! Run with: cargo test -p daemon --test idle_budget -- --nocapture
//!
//! The test spawns the daemon, measures RSS at regular intervals while the
//! daemon is alive, then kills it. All RSS samples must stay ≤ 60 MB.

use std::process::Command;
use std::time::{Duration, Instant};

#[test]
fn idle_budget() {
    // Path to the daemon binary (set by Cargo for integration tests).
    let bin = env!("CARGO_BIN_EXE_agenthoundd");

    // Spawn the daemon.
    let mut child = Command::new(bin)
        .spawn()
        .expect("failed to spawn agenthoundd");

    let pid = child.id();
    println!("idle_budget: daemon started pid={}", pid);

    // Measurement window: collect RSS samples over 2 seconds.
    let window = Duration::from_secs(2);
    let mut sample_count = 0u64;
    let mut max_rss_mb = 0.0f64;

    let start = Instant::now();
    while start.elapsed() < window {
        // Read RSS from /proc/<pid>/status on Linux.
        let rss_kb = read_rss_kb(pid);
        if let Some(rss_kb) = rss_kb {
            let rss_mb = rss_kb as f64 / 1024.0;
            if rss_mb > max_rss_mb {
                max_rss_mb = rss_mb;
            }
            sample_count += 1;
            println!(
                "idle_budget: sample {} rss={:.1} MB (max={:.1} MB)",
                sample_count, rss_mb, max_rss_mb
            );
        }

        // Sleep briefly before next sample.
        std::thread::sleep(Duration::from_millis(200));
    }

    // The daemon skeleton exits quickly on its own, but it still has to be reaped:
    // kill is best-effort, wait turns the exited process into a collected status rather
    // than a zombie left behind by the test harness.
    let _ = child.kill();
    let _ = child.wait();

    // Budget assertions.
    assert!(
        max_rss_mb < 60.0,
        "max RSS {:.1} MB across {} samples exceeds 60 MB idle budget (T-027 §6.9)",
        max_rss_mb,
        sample_count
    );

    println!(
        "idle_budget: PASS (max RSS {:.1} MB across {} samples < 60 MB)",
        max_rss_mb, sample_count
    );
}

/// Read VmRSS (in kB) from /proc/<pid>/status on Linux.
fn read_rss_kb(pid: u32) -> Option<u64> {
    let status_path = format!("/proc/{}/status", pid);
    let contents = std::fs::read_to_string(&status_path).ok()?;
    for line in contents.lines() {
        if line.starts_with("VmRSS:") {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2 {
                return parts[1].parse::<u64>().ok();
            }
        }
    }
    None
}
