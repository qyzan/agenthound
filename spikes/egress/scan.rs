// S1 spike, Rust port of scan.c: unprivileged socket -> pid -> lineage attribution.
// Std only; two extern clock calls instead of a libc dependency.
//
//   rustc -O -o /tmp/scan-rs scan.rs
//   /tmp/scan-rs --interval-ms 250 --mode tree --root PID --tree-refresh 10 --out FILE
//
// Prints "<monotonic_ns> <pid> <inode> <mode>" per match and a key=value summary on
// stderr. Uses CLOCK_MONOTONIC so timestamps line up with the Python harness.
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::process::exit;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}

extern "C" {
    fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
    fn nanosleep(req: *const Timespec, rem: *mut Timespec) -> i32;
    fn signal(sig: i32, handler: usize) -> usize;
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn on_term(_sig: i32) {
    STOP.store(true, Ordering::SeqCst);
}

const CLOCK_MONOTONIC: i32 = 1;
const CLOCK_PROCESS_CPUTIME_ID: i32 = 3;

fn clock(clk: i32) -> Timespec {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { clock_gettime(clk, &mut ts) };
    ts
}

fn now_ns() -> u64 {
    let ts = clock(CLOCK_MONOTONIC);
    (ts.tv_sec as u64) * 1_000_000_000 + ts.tv_nsec as u64
}

fn cpu_s() -> f64 {
    let ts = clock(CLOCK_PROCESS_CPUTIME_ID);
    ts.tv_sec as f64 + ts.tv_nsec as f64 / 1e9
}

fn status_field(key: &str) -> i64 {
    match fs::read_to_string("/proc/self/status") {
        Ok(s) => s
            .lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l[key.len()..].trim().parse::<i64>().ok())
            .unwrap_or(-1),
        Err(_) => -1,
    }
}

struct Args {
    interval_ms: u64,
    duration_ms: u64,
    mode: String,
    root: i32,
    tree_refresh: u64,
    out: String,
}

fn parse_args() -> Args {
    let mut a = Args {
        interval_ms: 2000,
        duration_ms: 20000,
        mode: "full".into(),
        root: 0,
        tree_refresh: 1,
        out: "/dev/stdout".into(),
    };
    let argv: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i + 1 < argv.len() {
        let v = argv[i + 1].clone();
        match argv[i].as_str() {
            "--interval-ms" => a.interval_ms = v.parse().unwrap_or(2000),
            "--duration-ms" => a.duration_ms = v.parse().unwrap_or(20000),
            "--mode" => a.mode = v,
            "--root" => a.root = v.parse().unwrap_or(0),
            "--tree-refresh" => a.tree_refresh = v.parse().unwrap_or(1),
            "--out" => a.out = v,
            _ => {}
        }
        i += 2;
    }
    a
}

/// ESTABLISHED inodes from /proc/net/tcp{,6}; returns (map, time_wait, close_wait).
fn established() -> (HashMap<u64, ()>, u64, u64) {
    let mut map = HashMap::with_capacity(256);
    let (mut tw, mut cw) = (0u64, 0u64);
    for f in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let text = match fs::read_to_string(f) {
            Ok(t) => t,
            Err(_) => continue,
        };
        for line in text.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 10 {
                continue;
            }
            let state = u32::from_str_radix(f[3], 16).unwrap_or(0);
            match state {
                0x01 => {
                    if let Ok(inode) = f[9].parse::<u64>() {
                        map.insert(inode, ());
                    }
                }
                0x06 => tw += 1,
                0x08 => cw += 1,
                _ => {}
            }
        }
    }
    (map, tw, cw)
}

fn ppid_of(pid: i32) -> Option<i32> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &s[s.rfind(')')? + 1..];
    let mut it = rest.split_whitespace();
    it.next()?; // state
    it.next()?.parse().ok()
}

fn pid_table() -> HashMap<i32, i32> {
    let mut m = HashMap::with_capacity(512);
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.flatten() {
            let name = e.file_name();
            let Some(pid) = name.to_str().and_then(|s| s.parse::<i32>().ok()) else {
                continue;
            };
            if let Some(pp) = ppid_of(pid) {
                m.insert(pid, pp);
            }
        }
    }
    m
}

fn in_tree(table: &HashMap<i32, i32>, root: i32, mut pid: i32) -> bool {
    for _ in 0..64 {
        if pid == root {
            return true;
        }
        match table.get(&pid) {
            Some(&p) if p > 0 => pid = p,
            _ => return false,
        }
    }
    false
}

fn main() {
    let a = parse_args();
    unsafe {
        signal(15, on_term as *const () as usize); // SIGTERM: the harness stops the sampler
        signal(2, on_term as *const () as usize); // SIGINT
    }
    let mut out: Box<dyn Write> = if a.out == "/dev/stdout" {
        Box::new(std::io::stdout())
    } else {
        match fs::File::create(&a.out) {
            Ok(f) => Box::new(f),
            Err(e) => {
                eprintln!("out: {e}");
                exit(2);
            }
        }
    };

    let ctxt_before = status_field("voluntary_ctxt_switches:");
    let ctxtn_before = status_field("nonvoluntary_ctxt_switches:");
    let cpu0 = cpu_s();
    let t_start = now_ns();
    let t_end = t_start + a.duration_ms * 1_000_000;

    let use_tree = a.mode == "tree" && a.root > 0;
    let mut table: HashMap<i32, i32> = HashMap::new();
    let (mut ticks, mut matches) = (0u64, 0u64);
    let (mut tick_sum, mut tick_max) = (0f64, 0f64);
    let (mut pids_scanned, mut est_sum, mut tw_sum) = (0u64, 0u64, 0u64);

    loop {
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        let t0 = now_ns();
        let (sockets, tw, _cw) = established();
        est_sum += sockets.len() as u64;
        tw_sum += tw;

        if use_tree && (ticks == 0 || a.tree_refresh <= 1 || ticks % a.tree_refresh == 0) {
            table = pid_table();
        }

        let pids: Vec<i32> = if use_tree {
            table.keys().copied().filter(|&p| in_tree(&table, a.root, p)).collect()
        } else {
            match fs::read_dir("/proc") {
                Ok(rd) => rd
                    .flatten()
                    .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse::<i32>().ok()))
                    .collect(),
                Err(_) => Vec::new(),
            }
        };

        for pid in pids {
            let Ok(fd) = fs::read_dir(format!("/proc/{pid}/fd")) else {
                continue;
            };
            pids_scanned += 1;
            for entry in fd.flatten() {
                let Ok(link) = fs::read_link(entry.path()) else {
                    continue;
                };
                let Some(s) = link.to_str() else { continue };
                let Some(rest) = s.strip_prefix("socket:[") else {
                    continue;
                };
                let Some(num) = rest.strip_suffix(']') else { continue };
                let Ok(inode) = num.parse::<u64>() else { continue };
                if sockets.contains_key(&inode) {
                    let _ = writeln!(out, "{} {pid} {inode} {}", now_ns(), a.mode);
                    matches += 1;
                }
            }
        }

        let dt = (now_ns() - t0) as f64 / 1000.0;
        tick_sum += dt;
        tick_max = tick_max.max(dt);
        ticks += 1;

        let next = t0 + a.interval_ms * 1_000_000;
        let now = now_ns();
        if next > now {
            let d = next - now;
            let req = Timespec { tv_sec: (d / 1_000_000_000) as i64, tv_nsec: (d % 1_000_000_000) as i64 };
            unsafe { nanosleep(&req, std::ptr::null_mut()) };
        }
        if now_ns() >= t_end || STOP.load(Ordering::SeqCst) {
            break;
        }
    }

    let cpu1 = cpu_s();
    let wall = (now_ns() - t_start) as f64 / 1e9;
    let ctxt_after = status_field("voluntary_ctxt_switches:");
    let ctxtn_after = status_field("nonvoluntary_ctxt_switches:");
    let _ = out.flush();
    eprintln!("mode={} interval_ms={} tree_refresh={} wall_s={:.3} ticks={}",
        a.mode, a.interval_ms, a.tree_refresh, wall, ticks);
    eprintln!("cpu_ms={:.1} cpu_pct={:.3}", (cpu1 - cpu0) * 1000.0,
        if wall > 0.0 { (cpu1 - cpu0) / wall * 100.0 } else { 0.0 });
    eprintln!("tick_avg_us={:.1} tick_max_us={:.1}",
        if ticks > 0 { tick_sum / ticks as f64 } else { 0.0 }, tick_max);
    eprintln!("pids_per_tick={:.1} established_per_tick={:.1} time_wait_per_tick={:.1}",
        if ticks > 0 { pids_scanned as f64 / ticks as f64 } else { 0.0 },
        if ticks > 0 { est_sum as f64 / ticks as f64 } else { 0.0 },
        if ticks > 0 { tw_sum as f64 / ticks as f64 } else { 0.0 });
    eprintln!("ctxt_voluntary_per_s={:.2} ctxt_involuntary_per_s={:.2} matches={}",
        if wall > 0.0 { (ctxt_after - ctxt_before) as f64 / wall } else { 0.0 },
        if wall > 0.0 { (ctxtn_after - ctxtn_before) as f64 / wall } else { 0.0 },
        matches);
}
