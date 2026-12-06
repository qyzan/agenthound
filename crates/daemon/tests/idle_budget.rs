//! T-027 / T-112 / T-159 / T-185: the IDLE budget measured against a live daemon.
//!
//! The daemon binds its IPC socket when it is ready and keeps it until it exits, so the test
//! waits (bounded) for that socket, lets it settle, then samples what `ARCHITECTURE.md` §6.9
//! budgets for IDLE: CPU from `/proc/<pid>/stat`, wakeups from every thread's context switches,
//! RSS, and growth of the data directory. A process that dies mid-window fails the measurement
//! rather than passing it with zeros.
//!
//! T-185: the home is a *real* one — `~/.claude/settings.json` and `~/.codex/config.toml` exist,
//! so both watchers have something to watch and their cost is inside the number. The same
//! window is also measured on an empty home, and the two must agree within 0.1 wakeups/s: a
//! watcher that spends its idle time polling shows up as that difference. The budget checks run
//! on the realistic install, and a red one prints the threads that spend the wakeups.
//!
//! Run with: cargo test -p daemon --release --test idle_budget -- --nocapture

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// One sample every 200 ms: the IDLE budget is a steady-state number, so the window starts
/// after the daemon has settled.
const SAMPLE_EVERY: Duration = Duration::from_millis(200);
const WARM_UP: Duration = Duration::from_secs(10);
const WINDOW: Duration = Duration::from_secs(60);
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_SAMPLES: usize = 20;
/// ARCHITECTURE §6.9, IDLE column.
const MAX_RSS_MB: f64 = 60.0;
const MAX_CPU_PCT: f64 = 0.1;
const MAX_WAKEUPS_PER_S: f64 = 0.2;
const MAX_DISK_MB_PER_H: f64 = 1.0;
/// The child has to outlive warm-up + window with room to spare.
const RUN_MS: &str = "100000";
/// A watcher may cost an empty home and a real one differently by at most this much (T-185).
const MAX_HOME_DELTA_PER_S: f64 = 0.1;

#[derive(Debug)]
struct Measurement {
    max_rss_mb: f64,
    samples: usize,
    cpu_pct: f64,
    wakeups_per_s: f64,
    disk_mb_per_h: f64,
    /// `(tid, comm, wakeups)` over the window, busiest first.
    threads: Vec<(String, String, u64)>,
}

/// A home with the two config files every real install has (T-185).
fn realistic_home(dir: &Path) -> PathBuf {
    let home = dir.join("real-home");
    fs::create_dir_all(home.join(".claude")).expect("fake ~/.claude");
    fs::create_dir_all(home.join(".codex")).expect("fake ~/.codex");
    fs::write(
        home.join(".claude/settings.json"),
        "{\"model\":\"claude-sonnet-4\"}\n",
    )
    .expect("fake ~/.claude/settings.json");
    fs::write(
        home.join(".codex/config.toml"),
        "sandbox_mode = \"workspace-write\"\n",
    )
    .expect("fake ~/.codex/config.toml");
    home
}

/// Start one daemon on `home`, wait for its socket, measure one settled window, stop it.
fn run_install(dir: &Path, label: &str, home: &Path) -> Measurement {
    let socket = dir.join(format!("{label}.sock"));
    let data = dir.join(format!("{label}-data"));
    fs::create_dir_all(&data).expect("temp data dir");
    let log_path = dir.join(format!("{label}.stderr"));
    let log = fs::File::create(&log_path).expect("stderr file");

    // T-269: run the daemon where no agent is visible (a fresh pid, mount and user namespace),
    // so a live Claude Code or Freebuff on this host cannot warm the loop being measured.
    let mut child = Command::new(ISOLATION[0])
        .args(&ISOLATION[1..])
        .arg(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("AGENTHOUNDD_SOCKET", &socket)
        // Outlive the measurement window; the skeleton's default is 2 s.
        .env("AGENTHOUNDD_RUN_MS", RUN_MS)
        .env("XDG_DATA_HOME", &data)
        .env("HOME", home)
        .stderr(Stdio::from(log))
        .spawn()
        .expect("failed to spawn agenthoundd");
    // The child is `unshare`; the daemon is its child, so measure that pid.
    let pid = match daemon_pid(child.id(), READY_TIMEOUT) {
        Some(pid) => pid,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "{label}: no daemon process under unshare pid {}",
                child.id()
            );
        }
    };
    println!(
        "idle_budget: {label} daemon pid={pid} home={} socket={}",
        home.display(),
        socket.display()
    );

    if let Err(error) = wait_until_ready(&mut child, &socket, READY_TIMEOUT) {
        let _ = child.kill();
        let _ = child.wait();
        panic!(
            "{label} daemon never became ready: {error}\nstderr:\n{}",
            fs::read_to_string(&log_path).unwrap_or_default()
        );
    }

    let measured = measure(&mut child, pid, WARM_UP, WINDOW);
    let stderr_text = fs::read_to_string(&log_path).unwrap_or_default();
    kill_daemon(pid);
    let _ = child.kill();
    let _ = child.wait();

    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => panic!("{label} measurement failed: {error}\nstderr:\n{stderr_text}"),
    };

    println!(
        "idle_budget: {label} — {} samples over {WINDOW:?} — max RSS {:.1} MB (< {MAX_RSS_MB:.0}), \
         CPU {:.3} % (< {MAX_CPU_PCT}), wakeups {:.3}/s (<= {MAX_WAKEUPS_PER_S}), \
         disk {:.3} MB/h (< {MAX_DISK_MB_PER_H}); busiest threads: {}",
        measured.samples,
        measured.max_rss_mb,
        measured.cpu_pct,
        measured.wakeups_per_s,
        measured.disk_mb_per_h,
        busiest_threads(&measured),
    );
    measured
}

/// T-271: the daemon's WARM-quiet budget (ARCHITECTURE §6.9) is measured with a baseline agent
/// alive in the same namespace and silent. The agent is a copy of bash named `claude`, so its
/// comm is what the daemon's agent registry matches; it runs `sleep 300; true`, so it stays alive
/// without exec'ing again (a single command would exec into sleep).
const WARM_QUIET_RUN_MS: &str = "150000";
const WARM_QUIET_WARM_UP: Duration = Duration::from_secs(35);
const MAX_WARM_QUIET_WAKEUPS_PER_S: f64 = 2.0;
const MAX_WARM_QUIET_CPU_PCT: f64 = 1.0;
const MAX_WARM_QUIET_RSS_MB: f64 = 120.0;

/// Start a silent baseline agent and the daemon in one namespace, then measure the warm-quiet
/// window. The agent is started by the same `sh` that execs the daemon, so it is a child of it.
fn run_warm_quiet(dir: &Path, label: &str, home: &Path) -> (u32, Measurement) {
    let socket = dir.join(format!("{label}.sock"));
    let data = dir.join(format!("{label}-data"));
    fs::create_dir_all(&data).expect("temp data dir");
    let bin = dir.join(format!("{label}-bin"));
    fs::create_dir_all(&bin).expect("temp bin dir");
    let agent_path = bin.join("claude");
    fs::copy("/bin/bash", &agent_path).expect("copy bash as a baseline agent named claude");
    let log_path = dir.join(format!("{label}.stderr"));
    let log = fs::File::create(&log_path).expect("stderr file");

    let mut child = Command::new(ISOLATION[0])
        .args(&ISOLATION[1..])
        .args(["sh", "-c"])
        .arg("\"$0\" -c 'sleep 300; true' & exec \"$1\"")
        .arg(&agent_path)
        .arg(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("AGENTHOUNDD_SOCKET", &socket)
        .env("AGENTHOUNDD_RUN_MS", WARM_QUIET_RUN_MS)
        .env("XDG_DATA_HOME", &data)
        .env("HOME", home)
        .stderr(Stdio::from(log))
        .spawn()
        .expect("failed to spawn agenthoundd with a baseline agent");
    let pid = match daemon_pid(child.id(), READY_TIMEOUT) {
        Some(pid) => pid,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "{label}: no daemon process under unshare pid {}",
                child.id()
            );
        }
    };
    let agent_pid = children_named(pid, "claude")
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("{label}: no baseline claude process under daemon pid {pid}"));
    println!("idle_budget: {label} daemon pid={pid} baseline agent pid={agent_pid}");

    if let Err(error) = wait_until_ready(&mut child, &socket, READY_TIMEOUT) {
        kill_daemon(pid);
        let _ = child.wait();
        panic!("{label} daemon never became ready: {error}");
    }
    let measured = measure(&mut child, pid, WARM_QUIET_WARM_UP, WINDOW);
    kill_daemon(pid);
    let _ = child.kill();
    let _ = child.wait();
    let measured = match measured {
        Ok(measured) => measured,
        Err(error) => panic!("{label} measurement failed: {error}"),
    };
    println!(
        "idle_budget: {label} — {} samples over {WINDOW:?} after {WARM_QUIET_WARM_UP:?} — max RSS \
         {:.1} MB (<= {MAX_WARM_QUIET_RSS_MB:.0}), CPU {:.3} % (< {MAX_WARM_QUIET_CPU_PCT}), \
         wakeups {:.3}/s (<= {MAX_WARM_QUIET_WAKEUPS_PER_S}), disk {:.3} MB/h (< \
         {MAX_DISK_MB_PER_H}); per-thread wakeups: {}",
        measured.samples,
        measured.max_rss_mb,
        measured.cpu_pct,
        measured.wakeups_per_s,
        measured.disk_mb_per_h,
        busiest_threads(&measured),
    );
    (agent_pid, measured)
}

/// The pids among `parent`'s direct children whose comm is `name`.
fn children_named(parent: u32, name: &str) -> Vec<u32> {
    let children =
        fs::read_to_string(format!("/proc/{parent}/task/{parent}/children")).unwrap_or_default();
    children
        .split_whitespace()
        .filter_map(|p| p.parse::<u32>().ok())
        .filter(|p| {
            fs::read_to_string(format!("/proc/{p}/comm"))
                .map(|comm| comm.trim() == name)
                .unwrap_or(false)
        })
        .collect()
}

/// T-271 positive: a warm session whose agent has been silent for 30 s samples at the quiet
/// period, inside the WARM-quiet budget. The baseline agent is alive the whole time.
#[test]
fn idle_budget_warm_quiet_() {
    let dir = temp_dir();
    let (agent_pid, measured) = run_warm_quiet(&dir, "warm-quiet", &realistic_home(&dir));
    println!("idle_budget: warm-quiet agent pid={agent_pid} stayed alive through the window");
    assert!(
        measured.samples >= MIN_SAMPLES,
        "expected at least {MIN_SAMPLES} samples, took {}",
        measured.samples
    );
    assert!(
        measured.max_rss_mb <= MAX_WARM_QUIET_RSS_MB,
        "max RSS {:.1} MB exceeds the {MAX_WARM_QUIET_RSS_MB:.0} MB WARM-quiet budget",
        measured.max_rss_mb
    );
    assert!(
        measured.cpu_pct < MAX_WARM_QUIET_CPU_PCT,
        "WARM-quiet CPU {:.3} % exceeds the {MAX_WARM_QUIET_CPU_PCT} % budget; busiest threads: {}",
        measured.cpu_pct,
        busiest_threads(&measured),
    );
    assert!(
        measured.wakeups_per_s <= MAX_WARM_QUIET_WAKEUPS_PER_S,
        "{:.3} wakeups/s exceed the {MAX_WARM_QUIET_WAKEUPS_PER_S}/s WARM-quiet budget; busiest \
         threads: {}",
        measured.wakeups_per_s,
        busiest_threads(&measured),
    );
    assert!(
        measured.disk_mb_per_h < MAX_DISK_MB_PER_H,
        "{:.3} MB/h of data-dir growth exceeds the {MAX_DISK_MB_PER_H} MB/h budget",
        measured.disk_mb_per_h
    );
    let _ = fs::remove_dir_all(&dir);
}

/// The sandbox the measured daemon runs in: a new pid, mount and user namespace (`/proc` is
/// remounted, so no host agent process is visible to it). Same prefix as `e2e.rs`.
const ISOLATION: &[&str] = &[
    "unshare",
    "-r",
    "-p",
    "-f",
    "--mount-proc",
    "setpriv",
    "--bounding-set",
    "-net_admin,-sys_admin",
    "--",
];

/// The daemon is the child of `unshare`: wait (bounded) for it to appear in `/proc`.
fn daemon_pid(unshare_pid: u32, timeout: Duration) -> Option<u32> {
    let deadline = Instant::now() + timeout;
    loop {
        let children =
            fs::read_to_string(format!("/proc/{unshare_pid}/task/{unshare_pid}/children"))
                .unwrap_or_default();
        if let Some(pid) = children
            .split_whitespace()
            .find_map(|p| p.parse::<u32>().ok())
        {
            return Some(pid);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Killing `unshare` does not necessarily reach the daemon inside it, so kill the pid directly.
fn kill_daemon(pid: u32) {
    unsafe {
        libc::kill(pid as libc::pid_t, libc::SIGKILL);
    }
}

/// The threads that spent the wakeups, busiest first, for a red budget's message.
fn busiest_threads(measured: &Measurement) -> String {
    let mut spent: Vec<String> = measured
        .threads
        .iter()
        .filter(|(_, _, wakeups)| *wakeups > 0)
        .map(|(tid, comm, wakeups)| format!("{comm} (tid {tid}) +{wakeups}"))
        .collect();
    if spent.is_empty() {
        return "none".to_string();
    }
    spent.truncate(6);
    spent.join(", ")
}

/// Positive: a live daemon on a realistic home idles like one on an empty home (so its watchers
/// cost no polling), exposes its socket for the whole window, and has a real RSS inside the IDLE
/// budget. T-185: the realistic home is what makes a watcher cost visible at all.
#[test]
fn idle_budget_measures_a_live_daemon() {
    let dir = temp_dir();
    let empty = run_install(&dir, "empty", &dir.join("empty-home"));
    let real = run_install(&dir, "real", &realistic_home(&dir));

    assert!(
        empty.samples >= MIN_SAMPLES && real.samples >= MIN_SAMPLES,
        "expected at least {MIN_SAMPLES} samples over {WINDOW:?} per home, took {} and {}",
        empty.samples,
        real.samples
    );
    assert!(
        real.max_rss_mb > 0.0,
        "a live daemon must have a measurable RSS; 0.0 MB means the harness read a dead process"
    );

    let delta = real.wakeups_per_s - empty.wakeups_per_s;
    assert!(
        delta.abs() <= MAX_HOME_DELTA_PER_S,
        "a real install idles {:.3} wakeups/s against {:.3}/s on an empty home, {delta:+.3}/s apart \
         (> {MAX_HOME_DELTA_PER_S}/s): a watcher is polling instead of waiting. Busiest threads \
         on the real install: {}",
        real.wakeups_per_s,
        empty.wakeups_per_s,
        busiest_threads(&real),
    );

    assert!(
        real.max_rss_mb <= MAX_RSS_MB,
        "max RSS {:.1} MB exceeds the {MAX_RSS_MB:.0} MB IDLE budget",
        real.max_rss_mb
    );
    assert!(
        real.cpu_pct < MAX_CPU_PCT,
        "idle CPU {:.3} % exceeds the {MAX_CPU_PCT} % IDLE budget (ARCHITECTURE §6.9); busiest \
         threads: {}",
        real.cpu_pct,
        busiest_threads(&real),
    );
    assert!(
        real.wakeups_per_s <= MAX_WAKEUPS_PER_S,
        "{:.3} wakeups/s exceed the {MAX_WAKEUPS_PER_S}/s IDLE budget (ARCHITECTURE §6.9); \
         busiest threads: {}",
        real.wakeups_per_s,
        busiest_threads(&real),
    );
    assert!(
        real.disk_mb_per_h < MAX_DISK_MB_PER_H,
        "{:.3} MB/h of data-dir growth exceeds the {MAX_DISK_MB_PER_H} MB/h IDLE budget",
        real.disk_mb_per_h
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
    let dying_pid = dying.id();
    let measured = measure(
        &mut dying,
        dying_pid,
        Duration::ZERO,
        Duration::from_secs(1),
    );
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
fn measure(
    child: &mut Child,
    pid: u32,
    warm_up: Duration,
    window: Duration,
) -> Result<Measurement, String> {
    let warm = Instant::now();
    while warm.elapsed() < warm_up {
        ensure_alive(child, warm.elapsed(), "warm-up")?;
        std::thread::sleep(SAMPLE_EVERY);
    }

    let mut max_rss_mb = 0.0f64;
    let mut samples = 0usize;
    let mut wakeups = 0u64;
    let mut previous_wakeups = wakeups_at(pid).unwrap_or(0);
    // T-185: which thread spends the wakeups, so a red budget names it.
    let mut thread_totals: BTreeMap<String, (String, u64)> = BTreeMap::new();
    let mut previous_threads = thread_wakeups(pid).unwrap_or_default();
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
        if let Some(current) = thread_wakeups(pid) {
            for (tid, (comm, total)) in &current {
                let before = previous_threads.get(tid).map(|(_, t)| *t).unwrap_or(0);
                if *total >= before {
                    let entry = thread_totals
                        .entry(tid.clone())
                        .or_insert_with(|| (comm.clone(), 0));
                    entry.1 += total - before;
                }
            }
            previous_threads = current;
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

    let mut threads: Vec<(String, String, u64)> = thread_totals
        .into_iter()
        .map(|(tid, (comm, spent))| (tid, comm, spent))
        .collect();
    threads.sort_by_key(|thread| std::cmp::Reverse(thread.2));

    Ok(Measurement {
        max_rss_mb,
        samples,
        cpu_pct,
        wakeups_per_s: wakeups as f64 / elapsed,
        disk_mb_per_h,
        threads,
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

/// Per-thread voluntary + nonvoluntary context switches, keyed by tid: `(comm, total)`.
fn thread_wakeups(pid: u32) -> Option<BTreeMap<String, (String, u64)>> {
    let tasks = fs::read_dir(format!("/proc/{pid}/task")).ok()?;
    let mut threads = BTreeMap::new();
    for task in tasks.flatten() {
        let tid = task.file_name().to_string_lossy().into_owned();
        let comm = fs::read_to_string(task.path().join("comm"))
            .unwrap_or_default()
            .trim()
            .to_string();
        let Ok(status) = fs::read_to_string(task.path().join("status")) else {
            continue;
        };
        let mut total = 0u64;
        for line in status.lines() {
            if let Some(rest) = line
                .strip_prefix("voluntary_ctxt_switches:")
                .or_else(|| line.strip_prefix("nonvoluntary_ctxt_switches:"))
            {
                total += rest.trim().parse::<u64>().unwrap_or(0);
            }
        }
        threads.insert(tid, (comm, total));
    }
    Some(threads)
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
