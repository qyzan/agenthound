//! T-027 / T-112 / T-159: the IDLE budget measured against a live daemon.
//!
//! The daemon binds its IPC socket when it is ready and keeps it until it exits, so the test
//! waits (bounded) for that socket, lets it settle, then samples what `ARCHITECTURE.md` §6.9
//! budgets for IDLE: CPU from `/proc/<pid>/stat`, wakeups from every thread's context switches,
//! RSS, and growth of the data directory. A process that dies mid-window fails the measurement
//! rather than passing it with zeros.
//!
//! Run with: cargo test -p daemon --release --test idle_budget -- --nocapture

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// One sample every 200 ms: the IDLE budget is a steady-state number, so the window starts
/// after the daemon has settled.
const SAMPLE_EVERY: Duration = Duration::from_millis(200);
const WARM_UP: Duration = Duration::from_secs(10);
const WINDOW: Duration = Duration::from_secs(20);
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_SAMPLES: usize = 20;
/// ARCHITECTURE §6.9, IDLE column.
const MAX_RSS_MB: f64 = 60.0;
const MAX_CPU_PCT: f64 = 0.1;
const MAX_WAKEUPS_PER_S: f64 = 0.2;
const MAX_DISK_MB_PER_H: f64 = 1.0;
/// The child has to outlive warm-up + window with room to spare.
const RUN_MS: &str = "60000";

#[derive(Debug)]
struct Measurement {
    max_rss_mb: f64,
    samples: usize,
    cpu_pct: f64,
    wakeups_per_s: f64,
    disk_mb_per_h: f64,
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
        .env("AGENTHOUNDD_RUN_MS", RUN_MS)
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
    println!("idle_budget: socket ready, warming up for {WARM_UP:?}");

    let measured = measure(&mut child, WARM_UP, WINDOW);
    let stderr_text = fs::read_to_string(&log_path).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();

    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => panic!("measurement failed: {error}\nstderr:\n{stderr_text}"),
    };

    println!(
        "idle_budget: {} samples over {WINDOW:?} — max RSS {:.1} MB (< {MAX_RSS_MB:.0}), \
         CPU {:.3} % (< {MAX_CPU_PCT}), wakeups {:.3}/s (<= {MAX_WAKEUPS_PER_S}), \
         disk {:.3} MB/h (< {MAX_DISK_MB_PER_H})",
        measured.samples,
        measured.max_rss_mb,
        measured.cpu_pct,
        measured.wakeups_per_s,
        measured.disk_mb_per_h,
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
    assert!(
        measured.cpu_pct < MAX_CPU_PCT,
        "idle CPU {:.3} % exceeds the {MAX_CPU_PCT} % IDLE budget (ARCHITECTURE §6.9)",
        measured.cpu_pct
    );
    assert!(
        measured.wakeups_per_s <= MAX_WAKEUPS_PER_S,
        "{:.3} wakeups/s exceed the {MAX_WAKEUPS_PER_S}/s IDLE budget (ARCHITECTURE §6.9)",
        measured.wakeups_per_s
    );
    assert!(
        measured.disk_mb_per_h < MAX_DISK_MB_PER_H,
        "{:.3} MB/h of data-dir growth exceeds the {MAX_DISK_MB_PER_H} MB/h IDLE budget",
        measured.disk_mb_per_h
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
    let measured = measure(&mut dying, Duration::ZERO, Duration::from_secs(1));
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

/// Warm up for `warm_up`, then measure for `window`: RSS high-water mark, CPU from the process's
/// own tick counters, wakeups from every thread's context switches, and data-dir growth.
fn measure(child: &mut Child, warm_up: Duration, window: Duration) -> Result<Measurement, String> {
    let pid = child.id();
    let warm = Instant::now();
    while warm.elapsed() < warm_up {
        ensure_alive(child, warm.elapsed(), "warm-up")?;
        std::thread::sleep(SAMPLE_EVERY);
    }

    let mut max_rss_mb = 0.0f64;
    let mut samples = 0usize;
    let mut wakeups = 0u64;
    let mut previous_wakeups = wakeups_at(pid).unwrap_or(0);
    let cpu_start =
        cpu_ticks(pid).ok_or_else(|| format!("no /proc/{pid}/stat CPU counters at the start"))?;
    // The data dir is whatever the daemon was pointed at (`XDG_DATA_HOME`); its size is read
    // from the process's own environment rather than guessed by the harness.
    let data_dir = child_data_dir(pid);
    let bytes_start = data_dir.as_deref().map(dir_bytes).unwrap_or(0);

    let start = Instant::now();
    while start.elapsed() < window {
        ensure_alive(child, start.elapsed(), "measurement")?;
        if let Some(rss_kb) = read_rss_kb(pid) {
            max_rss_mb = max_rss_mb.max(rss_kb as f64 / 1024.0);
            samples += 1;
        }
        if let Some(current) = wakeups_at(pid) {
            // A thread that exited takes its counters with it, so only a positive delta counts.
            wakeups += current.saturating_sub(previous_wakeups);
            previous_wakeups = current;
        }
        std::thread::sleep(SAMPLE_EVERY);
    }
    let elapsed = start.elapsed().as_secs_f64();

    let cpu_end =
        cpu_ticks(pid).ok_or_else(|| format!("no /proc/{pid}/stat CPU counters at the end"))?;
    if samples == 0 {
        return Err(format!(
            "no /proc/{pid}/status sample was readable during the window"
        ));
    }
    let ticks = cpu_end.saturating_sub(cpu_start) as f64;
    let cpu_pct = ticks / clock_ticks_per_second() / elapsed * 100.0;
    let grown = data_dir
        .as_deref()
        .map(dir_bytes)
        .unwrap_or(0)
        .saturating_sub(bytes_start);
    let disk_mb_per_h = grown as f64 / 1_000_000.0 / (elapsed / 3600.0);

    Ok(Measurement {
        max_rss_mb,
        samples,
        cpu_pct,
        wakeups_per_s: wakeups as f64 / elapsed,
        disk_mb_per_h,
    })
}

/// A process that died has no honest numbers: fail instead of measuring zeros.
fn ensure_alive(child: &mut Child, elapsed: Duration, phase: &str) -> Result<(), String> {
    if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
        return Err(format!(
            "the daemon exited after {elapsed:?} ({status}), during the {phase} phase"
        ));
    }
    Ok(())
}

/// `utime + stime` from `/proc/<pid>/stat`, in clock ticks. The fields are read after the last
/// `)`, because the executable name may contain spaces and parentheses.
fn cpu_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = rest.split_whitespace().collect();
    // Field 3 is the first after the name, so utime (14) and stime (15) are 11 and 12 here.
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(utime + stime)
}

fn clock_ticks_per_second() -> f64 {
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if ticks > 0 { ticks as f64 } else { 100.0 }
}

/// Voluntary + nonvoluntary context switches, summed over every thread of the daemon.
fn wakeups_at(pid: u32) -> Option<u64> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).ok()?;
    let mut total = 0u64;
    for task in tasks.flatten() {
        let Ok(status) = fs::read_to_string(task.path().join("status")) else {
            continue;
        };
        for line in status.lines() {
            if let Some(rest) = line
                .strip_prefix("voluntary_ctxt_switches:")
                .or_else(|| line.strip_prefix("nonvoluntary_ctxt_switches:"))
            {
                total += rest.trim().parse::<u64>().unwrap_or(0);
            }
        }
    }
    Some(total)
}

/// The data directory the child was started with, from its environment.
fn child_data_dir(pid: u32) -> Option<PathBuf> {
    let environ = fs::read(format!("/proc/{pid}/environ")).ok()?;
    environ
        .split(|byte| *byte == 0)
        .filter_map(|entry| std::str::from_utf8(entry).ok())
        .find_map(|entry| entry.strip_prefix("XDG_DATA_HOME=").map(PathBuf::from))
}

/// Bytes of every regular file below `dir`.
fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            total += dir_bytes(&entry.path());
        } else {
            total += meta.len();
        }
    }
    total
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
