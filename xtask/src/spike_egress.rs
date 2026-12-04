//! Spike T-090: can an unprivileged sampler attribute **short** HTTPS-shaped connections
//! (200–800 ms) to the process that made them, and at what CPU/wakeup cost?
//!
//! The first S1 run (`spikes/egress/`, 2026-12-01) answered this with a separate sampler
//! binary and a Python harness, and the specs moved from 2 s to 250 ms WARM because a
//! connection of duration `D` is seen with probability ≈ `D / interval`. This module is the
//! same measurement in the shape the card's Verify names: one process, a local TCP server that
//! holds each connection, workers making `--requests` short connections, and a sampler thread
//! that does the real join — `/proc/net/tcp` ESTABLISHED inode → `/proc/<pid>/fd` holder.
//!
//! Nothing here is product code. The numbers gate AI-EXF-014 and the §6.4 sampling claim.

use std::collections::HashSet;
use std::fs;
use std::net::{TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Sampling intervals to measure: the old spec (2 s), the settled WARM (250 ms), and both
/// sides of it, so the arithmetic `coverage ≈ hold / interval` is visible in one table.
const PROFILES_MS: [u64; 4] = [2_000, 500, 250, 100];

/// The interval `detection-spec` §5 settled on after the first S1 run.
const SPEC_INTERVAL_MS: u64 = 250;

/// WARM CPU budget (`ARCHITECTURE` §6.9), raised from 2 % by the S1 verdict.
const SPEC_CPU_PERCENT: f64 = 3.0;

/// Coverage the card requires at the spec interval.
const SPEC_COVERAGE_PERCENT: f64 = 90.0;

/// Connection hold time, the shape agents actually make.
const HOLD_MS: (u64, u64) = (200, 800);

struct Row {
    interval_ms: u64,
    total: usize,
    covered: usize,
    tick_ms: f64,
    cpu_percent: f64,
    wakeups_per_second: f64,
    rss_mb: f64,
}

impl Row {
    fn coverage_percent(&self) -> f64 {
        if self.total == 0 {
            return 0.0;
        }
        self.covered as f64 * 100.0 / self.total as f64
    }
}

pub fn run(requests: usize) -> ExitCode {
    let requests = requests.max(1);
    let (port, server_stop) = start_server();
    println!(
        "T-090: {} short connections per profile ({}–{} ms hold), local TCP, sampler in this process",
        requests, HOLD_MS.0, HOLD_MS.1
    );
    println!(
        "{:>10} {:>8} {:>9} {:>9} {:>8} {:>11} {:>9}",
        "interval", "requests", "coverage", "tick_ms", "cpu%", "wakeups/s", "rss_mb"
    );
    println!("{}", "-".repeat(72));

    let mut rows = Vec::new();
    for interval_ms in PROFILES_MS {
        let row = profile(port, interval_ms, requests);
        println!(
            "{:>8}ms {:>8} {:>8.0}% {:>9.2} {:>8.2} {:>11.1} {:>9.1}",
            row.interval_ms,
            row.total,
            row.coverage_percent(),
            row.tick_ms,
            row.cpu_percent,
            row.wakeups_per_second,
            row.rss_mb
        );
        rows.push(row);
    }
    server_stop.store(true, Ordering::SeqCst);

    let Some(spec) = rows.iter().find(|row| row.interval_ms == SPEC_INTERVAL_MS) else {
        eprintln!("xtask: no profile at the spec interval");
        return ExitCode::FAILURE;
    };

    println!();
    println!(
        "spec profile: {} ms WARM · coverage {:.0}% (needs ≥ {:.0}%) · cpu {:.2}% (budget {:.1}%)",
        spec.interval_ms,
        spec.coverage_percent(),
        SPEC_COVERAGE_PERCENT,
        spec.cpu_percent,
        SPEC_CPU_PERCENT
    );

    let mut ok = true;
    if spec.coverage_percent() < SPEC_COVERAGE_PERCENT {
        eprintln!(
            "xtask: coverage {:.0}% is below {:.0}% at {} ms",
            spec.coverage_percent(),
            SPEC_COVERAGE_PERCENT,
            SPEC_INTERVAL_MS
        );
        ok = false;
    }
    if spec.cpu_percent > SPEC_CPU_PERCENT {
        eprintln!(
            "xtask: sampler cpu {:.2}% exceeds the {:.1}% WARM budget",
            spec.cpu_percent, SPEC_CPU_PERCENT
        );
        ok = false;
    }

    if ok {
        println!("verdict: attribution holds at the spec interval.");
        ExitCode::SUCCESS
    } else {
        println!("verdict: the polling attribution claim fails at the spec interval.");
        ExitCode::FAILURE
    }
}

/// One interval: sampler thread + two workers making `requests` short connections.
fn profile(port: u16, interval_ms: u64, requests: usize) -> Row {
    let connections = Arc::new(Mutex::new(Vec::<u16>::new()));
    let samples = Arc::new(Mutex::new(Vec::<HashSet<u16>>::new()));
    let stop = Arc::new(AtomicBool::new(false));

    let sampler = {
        let samples = Arc::clone(&samples);
        let stop = Arc::clone(&stop);
        thread::spawn(move || {
            let cpu_start = thread_cpu();
            let wakeups_start = thread_wakeups();
            let wall_start = Instant::now();
            let mut ticks = 0u32;
            let mut tick_time = Duration::ZERO;

            while !stop.load(Ordering::SeqCst) {
                let tick_start = Instant::now();
                let ports = sample_own_ports();
                tick_time += tick_start.elapsed();
                samples.lock().unwrap().push(ports);
                ticks += 1;
                thread::sleep(Duration::from_millis(interval_ms));
            }

            (
                thread_cpu().saturating_sub(cpu_start),
                thread_wakeups().saturating_sub(wakeups_start),
                wall_start.elapsed(),
                ticks,
                tick_time,
            )
        })
    };

    let per_worker = requests.div_ceil(2);
    let workers: Vec<_> = (0..2)
        .map(|worker| {
            let connections = Arc::clone(&connections);
            let count = if worker == 0 {
                requests - (requests - per_worker).min(requests)
            } else {
                per_worker
            };
            thread::spawn(move || connect_short(port, count, &connections, worker as u64 + 1))
        })
        .collect();
    for worker in workers {
        let _ = worker.join();
    }
    stop.store(true, Ordering::SeqCst);

    let (cpu, wakeups, wall, ticks, tick_time) = sampler.join().expect("sampler thread");
    let sampled = samples.lock().unwrap().clone();
    let ports = connections.lock().unwrap().clone();

    let covered = ports
        .iter()
        .filter(|port| sampled.iter().any(|seen| seen.contains(port)))
        .count();
    let wall_seconds = wall.as_secs_f64().max(f64::MIN_POSITIVE);

    Row {
        interval_ms,
        total: ports.len(),
        covered,
        tick_ms: if ticks == 0 {
            0.0
        } else {
            tick_time.as_secs_f64() * 1000.0 / f64::from(ticks)
        },
        cpu_percent: cpu.as_secs_f64() * 100.0 / wall_seconds,
        wakeups_per_second: wakeups as f64 / wall_seconds,
        rss_mb: rss_kb() as f64 / 1024.0,
    }
}

/// Make `count` connections, each held 200–800 ms, recording the local port the kernel gave
/// us — that port is what the sampler has to see.
fn connect_short(port: u16, count: usize, out: &Mutex<Vec<u16>>, seed: u64) {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    for _ in 0..count {
        state = xorshift(state);
        let span = HOLD_MS.1 - HOLD_MS.0 + 1;
        let hold = HOLD_MS.0 + state % span;
        let Ok(stream) = TcpStream::connect(("127.0.0.1", port)) else {
            continue;
        };
        if let Ok(local) = stream.local_addr() {
            out.lock().unwrap().push(local.port());
        }
        thread::sleep(Duration::from_millis(hold));
        drop(stream);
    }
}

fn xorshift(mut state: u64) -> u64 {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    state
}

/// A server that keeps every accepted connection open longer than the client holds it, so the
/// socket is ESTABLISHED for the whole measured window.
fn start_server() -> (u16, Arc<AtomicBool>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind the spike server");
    let port = listener.local_addr().expect("server address").port();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            if flag.load(Ordering::SeqCst) {
                break;
            }
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(HOLD_MS.1 + 200));
                drop(stream);
            });
        }
    });
    (port, stop)
}

/// The real join: ESTABLISHED sockets from `/proc/net/tcp{,6}` whose inode this process holds
/// in its fd table. Only those sockets can be attributed to us.
fn sample_own_ports() -> HashSet<u16> {
    let pid = std::process::id();
    let mut inodes: HashSet<String> = HashSet::new();
    if let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) {
        for entry in entries.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let text = target.to_string_lossy();
            if let Some(rest) = text.strip_prefix("socket:[")
                && let Some(inode) = rest.strip_suffix(']')
            {
                inodes.insert(inode.to_string());
            }
        }
    }

    let mut ports = HashSet::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 {
                continue;
            }
            // `01` is TCP_ESTABLISHED.
            if fields[3] != "01" || !inodes.contains(fields[9]) {
                continue;
            }
            if let Some((_, port)) = fields[1].split_once(':')
                && let Ok(port) = u16::from_str_radix(port, 16)
            {
                ports.insert(port);
            }
        }
    }
    ports
}

fn thread_cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    if rc != 0 {
        return Duration::ZERO;
    }
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// Voluntary context switches of this thread: one sleep is one wakeup.
fn thread_wakeups() -> u64 {
    let tid = unsafe { libc::syscall(libc::SYS_gettid) };
    let path = format!("/proc/self/task/{tid}/status");
    let Ok(text) = fs::read_to_string(path) else {
        return 0;
    };
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("voluntary_ctxt_switches:") {
            return value.trim().parse().unwrap_or(0);
        }
    }
    0
}

fn rss_kb() -> u64 {
    let Ok(text) = fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("VmRSS:") {
            return value.trim().trim_end_matches(" kB").parse().unwrap_or(0);
        }
    }
    0
}
