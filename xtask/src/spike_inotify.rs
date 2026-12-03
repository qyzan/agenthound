//! Spike T-094: how many inotify events reach a watch during real work, and whether the
//! 200 ms per-path debounce and the path attribution survive it.
//!
//! The sensor in `crates/sensors/src/sensor_file.rs` polls instead of using inotify, so this
//! measures the *kernel* side an inotify-based watch would get: directory watches on the agent
//! config dirs and on the project (where the secret files live), the raw rate, what the debounce
//! folds, and whether a write-then-rename still reports the final path.
//!
//! Nothing here is product code: it lives in xtask because the card's Verify runs it.

use std::collections::HashMap;
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Everything a file sensor cares about, minus access-only noise.
const MASK: u32 = libc::IN_CREATE
    | libc::IN_MODIFY
    | libc::IN_CLOSE_WRITE
    | libc::IN_MOVED_TO
    | libc::IN_MOVED_FROM
    | libc::IN_DELETE
    | libc::IN_ATTRIB
    | libc::IN_MOVE_SELF
    | libc::IN_DELETE_SELF
    | libc::IN_IGNORED;

/// inotify is not recursive: a watcher walks the existing tree and adds a watch for every
/// directory it sees being created. Deeper than this and `node_modules` alone needs tens of
/// thousands of watches; the spike records the limit rather than hiding it.
const MAX_DEPTH: usize = 6;

/// The debounce the card asks about (`crates/sensors/src/sensor_file.rs`, `interval_ms`).
const DEBOUNCE_MS: u128 = 200;

/// One inotify event, already resolved to the path it happened at.
#[derive(Clone, Debug)]
struct Record {
    /// Offset from the watcher's start, so rates are relative and two runs compare.
    at: Duration,
    wd: i32,
    path: PathBuf,
    name: String,
    mask: u32,
}

/// Watch `path` and everything under it, up to `MAX_DEPTH`.
///
/// Called again whenever a directory appears mid-run: cargo renames a fully built target tree
/// into place, so a single `inotify_add_watch` on the new name would miss every file inside it.
fn add_tree_at(
    fd: i32,
    wds: &Arc<Mutex<HashMap<i32, (PathBuf, usize)>>>,
    path: &Path,
    depth: usize,
) -> io::Result<()> {
    let c_path = CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path has a NUL"))?;
    let wd = unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), MASK) };
    if wd < 0 {
        return Err(io::Error::last_os_error());
    }
    wds.lock()
        .expect("wd map")
        .insert(wd, (path.to_path_buf(), depth));
    if depth >= MAX_DEPTH {
        return Ok(());
    }
    if let Ok(entries) = fs::read_dir(path) {
        for entry in entries.flatten() {
            if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                let _ = add_tree_at(fd, wds, &entry.path(), depth + 1);
            }
        }
    }
    Ok(())
}

struct Watcher {
    fd: i32,
    wds: Arc<Mutex<HashMap<i32, (PathBuf, usize)>>>,
    records: Arc<Mutex<Vec<Record>>>,
    stop: Arc<AtomicBool>,
    start: Instant,
    threads: Vec<thread::JoinHandle<()>>,
}

impl Watcher {
    fn new(roots: &[PathBuf]) -> io::Result<Self> {
        let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let wds: Arc<Mutex<HashMap<i32, (PathBuf, usize)>>> = Arc::new(Mutex::new(HashMap::new()));
        let records = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let start = Instant::now();
        let watcher = Self {
            fd,
            wds,
            records,
            stop,
            start,
            threads: Vec::new(),
        };
        for root in roots {
            watcher.add_tree(root, 0)?;
        }
        Ok(watcher)
    }

    fn add_tree(&self, path: &Path, depth: usize) -> io::Result<()> {
        add_tree_at(self.fd, &self.wds, path, depth)
    }

    /// Watch one file by inode, the way a naive sensor does — this is what the spec says not to
    /// do, and the editor workload shows why.
    fn add_file(&self, path: &Path) -> io::Result<i32> {
        let c_path = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path has a NUL"))?;
        let wd = unsafe { libc::inotify_add_watch(self.fd, c_path.as_ptr(), MASK) };
        if wd < 0 {
            return Err(io::Error::last_os_error());
        }
        self.wds
            .lock()
            .expect("wd map")
            .insert(wd, (path.to_path_buf(), 0));
        Ok(wd)
    }

    fn spawn_reader(&mut self) {
        let fd = self.fd;
        let wds = self.wds.clone();
        let records = self.records.clone();
        let stop = self.stop.clone();
        let start = self.start;
        self.threads.push(thread::spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            while !stop.load(Ordering::SeqCst) {
                let read =
                    unsafe { libc::read(fd, buf.as_mut_ptr().cast::<libc::c_void>(), buf.len()) };
                if read <= 0 {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                let at = Instant::now();
                let mut offset = 0usize;
                let mut batch = Vec::new();
                while offset + std::mem::size_of::<libc::inotify_event>() <= read as usize {
                    let event =
                        unsafe { &*(buf.as_ptr().add(offset) as *const libc::inotify_event) };
                    let name_start = offset + std::mem::size_of::<libc::inotify_event>();
                    let name_end = name_start + event.len as usize;
                    let name = buf[name_start..name_end.min(read as usize)]
                        .split(|b| *b == 0)
                        .next()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .unwrap_or_default();
                    let (parent, depth) = wds
                        .lock()
                        .expect("wd map")
                        .get(&event.wd)
                        .cloned()
                        .unwrap_or_else(|| (PathBuf::new(), 0));
                    let path = if name.is_empty() {
                        parent.clone()
                    } else {
                        parent.join(&name)
                    };
                    batch.push(Record {
                        at: at.saturating_duration_since(start),
                        wd: event.wd,
                        path: path.clone(),
                        name: name.clone(),
                        mask: event.mask,
                    });
                    // A watcher has to walk into directories the workload creates.
                    let created = event.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0;
                    if created && event.mask & libc::IN_ISDIR != 0 && depth < MAX_DEPTH {
                        let _ = add_tree_at(fd, &wds, &path, depth + 1);
                    }
                    offset = name_end;
                }
                let mut records = records.lock().expect("records");
                records.extend(batch);
            }
        }));
    }

    fn finish(mut self) -> Vec<Record> {
        thread::sleep(Duration::from_millis(300)); // drain
        self.stop.store(true, Ordering::SeqCst);
        for handle in self.threads.drain(..) {
            let _ = handle.join();
        }
        unsafe { libc::close(self.fd) };
        self.records.lock().expect("records").clone()
    }
}

/// One workload: what was run, and what the watches saw.
struct Run {
    name: &'static str,
    duration: Duration,
    records: Vec<Record>,
    env_wd: Option<i32>,
    watches: usize,
}

pub fn run(list: &str, dump_paths: bool) -> ExitCode {
    let workloads: Vec<&str> = list
        .split(',')
        .map(str::trim)
        .filter(|w| !w.is_empty())
        .collect();
    if workloads.is_empty() {
        eprintln!("spike inotify: --workload needs at least one of: npm,cargo,editor");
        return ExitCode::FAILURE;
    }
    for workload in &workloads {
        if !matches!(*workload, "npm" | "cargo" | "editor") {
            eprintln!("spike inotify: unknown workload `{workload}` (npm, cargo, editor)");
            return ExitCode::FAILURE;
        }
    }

    println!("inotify spike (T-094) — debounce {DEBOUNCE_MS} ms, max watch depth {MAX_DEPTH}");
    println!("kernel inotify, directory watches on agent config dirs + the project tree");
    for workload in workloads {
        match run_one(workload) {
            Ok(run) => {
                report(&run);
                if dump_paths {
                    let mut counts: Vec<(&Path, usize)> = Vec::new();
                    for record in &run.records {
                        match counts.iter_mut().find(|(p, _)| *p == record.path.as_path()) {
                            Some((_, count)) => *count += 1,
                            None => counts.push((record.path.as_path(), 1)),
                        }
                    }
                    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
                    for (path, count) in counts.iter().take(40) {
                        println!("     {count:>5}  {}", display_path(path));
                    }
                }
            }
            Err(error) => {
                println!("\n== {workload} — could not run: {error}");
            }
        }
    }
    ExitCode::SUCCESS
}

struct Sandbox {
    root: PathBuf,
    home: PathBuf,
    project: PathBuf,
}

impl Sandbox {
    fn new(name: &str) -> io::Result<Self> {
        let root = std::env::temp_dir().join(format!("ah-inotify-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let project = root.join("project");
        fs::create_dir_all(home.join(".claude"))?;
        fs::create_dir_all(home.join(".npm"))?;
        fs::create_dir_all(home.join(".cargo"))?;
        fs::create_dir_all(project.join(".claude"))?;
        fs::create_dir_all(project.join("crate/src"))?;

        // An agent config dir with a credential store, and a project with a secret file.
        fs::write(
            home.join(".claude/settings.json"),
            "{\"model\":\"spike\"}\n",
        )?;
        fs::write(
            home.join(".claude/.credentials.json"),
            "{\"token\":\"fake\"}\n",
        )?;
        fs::write(project.join(".claude/settings.json"), "{}\n")?;
        fs::write(project.join(".env"), "API_TOKEN=spike\n")?;

        // A tiny crate for `cargo build`: no dependencies, so the build is offline.
        fs::write(
            project.join("crate/Cargo.toml"),
            "[package]\nname = \"spike-tiny\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nserde = { version = \"1\", features = [\"derive\"] }\nserde_json = \"1\"\n\n[workspace]\n",
        )?;
        fs::write(
            project.join("crate/src/main.rs"),
            "use serde::Serialize;\n\n#[derive(Serialize)]\nstruct Spike {\n    spike: bool,\n}\n\nfn main() {\n    let value = serde_json::json!({ \"spike\": true });\n    let spike = Spike { spike: true };\n    println!(\"{value} {}\", serde_json::to_string(&spike).unwrap());\n}\n",
        )?;

        // One small package, so `npm install` does a real install rather than failing on a
        // missing lockfile.
        fs::write(
            project.join("package.json"),
            "{\n  \"name\": \"spike-project\",\n  \"version\": \"1.0.0\",\n  \"dependencies\": { \"express\": \"4.21.2\" }\n}\n",
        )?;

        Ok(Self {
            root,
            home,
            project,
        })
    }

    fn watch_roots(&self) -> Vec<PathBuf> {
        vec![
            self.home.join(".claude"),
            self.home.join(".npm"),
            self.home.join(".cargo"),
            self.project.clone(),
        ]
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_one(name: &str) -> Result<Run, String> {
    let sandbox = Sandbox::new(name).map_err(|e| e.to_string())?;
    let mut watcher = Watcher::new(&sandbox.watch_roots()).map_err(|e| format!("inotify: {e}"))?;
    // The naive file-level watch, to show it dies when the file is replaced.
    let env_wd = watcher
        .add_file(&sandbox.project.join(".env"))
        .map_err(|e| format!("inotify file watch: {e}"))?;
    watcher.spawn_reader();

    let started = Instant::now();
    match name {
        "npm" => run_npm(&sandbox)?,
        "cargo" => run_cargo(&sandbox)?,
        "editor" => run_editor(&sandbox)?,
        other => return Err(format!("unknown workload {other}")),
    }
    let duration = started.elapsed();
    let watches = watcher.wds.lock().expect("wd map").len();
    let records = watcher.finish();

    Ok(Run {
        name: leak_name(name),
        duration,
        records,
        env_wd: Some(env_wd),
        watches,
    })
}

fn leak_name(name: &str) -> &'static str {
    match name {
        "npm" => "npm",
        "cargo" => "cargo",
        "editor" => "editor",
        _ => "unknown",
    }
}

fn run_npm(sandbox: &Sandbox) -> Result<(), String> {
    let status = Command::new("npm")
        .args(["install", "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(&sandbox.project)
        .env("HOME", &sandbox.home)
        .env("npm_config_cache", sandbox.home.join(".npm"))
        .env("npm_config_update_notifier", "false")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("npm: {e}"))?;
    if !status.status.success() {
        return Err(format!(
            "npm install failed: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ));
    }
    Ok(())
}

/// The toolchain lives under `$RUSTUP_HOME` (default `$HOME/.rustup`). The sandbox replaces
/// `HOME`, so without passing the real one through the shim cannot pick a toolchain at all.
fn rustup_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("RUSTUP_HOME") {
        return Some(PathBuf::from(home));
    }
    let real_home = PathBuf::from(std::env::var_os("HOME")?);
    let candidate = real_home.join(".rustup");
    candidate.is_dir().then_some(candidate)
}

fn run_cargo(sandbox: &Sandbox) -> Result<(), String> {
    let mut command = Command::new("cargo");
    if let Some(rustup) = rustup_home() {
        command.env("RUSTUP_HOME", rustup);
    }
    let output = command
        .args(["build", "--quiet"])
        .current_dir(sandbox.project.join("crate"))
        .env("HOME", &sandbox.home)
        .env("CARGO_HOME", sandbox.home.join(".cargo"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("cargo: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo build failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// What an editor save looks like: write a sibling temp file, then rename it over the target.
/// Twenty of them, 25 ms apart, so the burst is plausible rather than a tight loop.
fn run_editor(sandbox: &Sandbox) -> Result<(), String> {
    for i in 0..20 {
        for target in [
            sandbox.project.join(".env"),
            sandbox.project.join(".claude/settings.json"),
        ] {
            let tmp = target.with_extension("tmp-spike");
            fs::write(&tmp, format!("API_TOKEN=spike-{i}\n"))
                .map_err(|e| format!("write {}: {e}", tmp.display()))?;
            fs::rename(&tmp, &target).map_err(|e| format!("rename: {e}"))?;
        }
        thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn report(run: &Run) {
    let seconds = run.duration.as_secs_f64().max(0.001);
    let total = run.records.len();
    let mut paths: HashMap<&Path, usize> = HashMap::new();
    for record in &run.records {
        *paths.entry(record.path.as_path()).or_insert(0) += 1;
    }

    // 100 ms windows of event rate, from the first event to the last: the shape the daemon's
    // timer wheel and the sensor's 100 ms poll actually see.
    let mut windows: HashMap<u64, usize> = HashMap::new();
    for record in &run.records {
        let window = record.at.as_millis() as u64 / 100;
        *windows.entry(window).or_insert(0) += 1;
    }
    let last_window = windows.keys().copied().max().unwrap_or(0);
    let mut histogram = [0usize; 5];
    for window in 0..=last_window {
        let count = windows.get(&window).copied().unwrap_or(0);
        let rate = count * 10; // events in 100 ms → events/s
        let bucket = match rate {
            0 => 0,
            1..=9 => 1,
            10..=99 => 2,
            100..=999 => 3,
            _ => 4,
        };
        histogram[bucket] += 1;
    }
    let peak = histogram_rate(&windows);
    let mut per_second: HashMap<u64, usize> = HashMap::new();
    for record in &run.records {
        *per_second
            .entry(record.at.as_millis() as u64 / 1000)
            .or_insert(0) += 1;
    }
    let sustained = per_second.values().copied().max().unwrap_or(0);

    // The 200 ms debounce, replayed over the event stream with the sensor's semantics: one
    // report per path per window, and a suppressed change still folds into the window.
    let mut last_report: HashMap<&Path, Duration> = HashMap::new();
    let mut reported = 0usize;
    for record in &run.records {
        let elapsed = last_report
            .get(record.path.as_path())
            .map(|last| record.at.saturating_sub(*last).as_millis())
            .unwrap_or(u128::MAX);
        if elapsed >= DEBOUNCE_MS {
            last_report.insert(record.path.as_path(), record.at);
            reported += 1;
        }
    }
    let busiest = paths.iter().max_by_key(|(_, count)| **count);

    println!(
        "\n== {} — {:.2} s · {} raw events ({:.0}/s) · {} distinct paths · worst 1 s window {} event/s · peak {} event/s",
        run.name,
        seconds,
        total,
        total as f64 / seconds,
        paths.len(),
        sustained,
        peak
    );
    println!(
        "   {} directory watches (inotify is not recursive; depth ≤ {MAX_DEPTH})",
        run.watches
    );
    if let Some((path, count)) = busiest {
        println!(
            "   busiest path {} events ({:.0}/s): {}",
            count,
            *count as f64 / seconds,
            display_path(path)
        );
    }
    println!(
        "   debounce {DEBOUNCE_MS} ms → {} reports ({}% folded)",
        reported,
        100 - (reported * 100).checked_div(total).unwrap_or(0)
    );
    println!("   rate histogram (event/s in 100 ms windows):");
    let labels = ["0/s", "1-9/s", "10-99/s", "100-999/s", ">=1000/s"];
    let max_bucket = histogram.iter().copied().max().unwrap_or(1).max(1);
    for (label, count) in labels.iter().zip(histogram.iter()) {
        let bar = "#".repeat(count * 40 / max_bucket);
        println!("     {label:>10}  {count:>5}  {bar}");
    }

    if let Some(wd) = run.env_wd.filter(|_| run.name == "editor") {
        let dir_events: Vec<&Record> = run
            .records
            .iter()
            .filter(|r| r.name == ".env" && r.wd != wd)
            .collect();
        let moved_to = dir_events.iter().any(|r| r.mask & libc::IN_MOVED_TO != 0);
        let file_events = run.records.iter().filter(|r| r.wd == wd).count();
        let file_ignored = run
            .records
            .iter()
            .any(|r| r.wd == wd && r.mask & libc::IN_IGNORED != 0);
        println!(
            "   write->rename .env: dir watch reports MOVED_TO {} ({} events on `.env`) · file watch {} events, {}",
            if moved_to { "yes" } else { "no" },
            dir_events.len(),
            file_events,
            if file_ignored {
                "IN_IGNORED (dead after the rename)"
            } else {
                "alive"
            }
        );
    }
}

fn histogram_rate(windows: &HashMap<u64, usize>) -> usize {
    windows.values().copied().max().unwrap_or(0) * 10
}

/// Keep the output readable: the sandbox prefix is noise on every row.
fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    match text.find("/project/") {
        Some(index) => format!("project/{}", &text[index + "/project/".len()..]),
        None => match text.find("/home/") {
            Some(index) => format!("home/{}", &text[index + "/home/".len()..]),
            None => text,
        },
    }
}
