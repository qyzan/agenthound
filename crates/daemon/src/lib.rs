//! The daemon run loop, as a library.
//!
//! T-128 moved it out of `main.rs` so `agenthound up` can share it (T-131). It starts
//! `sensor-file` over the agent config directories and `sensor-process`, seals one `Event` per
//! observation, appends it to the SQLite store, and keeps the alert delivery loop from
//! T-042/T-043 running. The IPC socket is bound before any sensor starts, so it stays the
//! readiness signal; serving it is T-130.
//!
//! Lifetime: the loop serves until shutdown. `AGENTHOUNDD_RUN_MS` keeps a bounded run for the
//! idle-budget test (T-112) and is the only way the process exits on its own.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use agenthound_core::settings::{Document, Settings, Sink, config_path};
use agenthound_core::{Event, EventKind, Fidelity, IpcServer, Proc, Sensor, Store, StoreError};
use alert::{
    AlertEnvelope, AlertSink, BoundedSpool, DeliveryLoop, DeliveryStatus, FileSink, SpoolConfig,
};
use sensors::{FileEvent, ProcessEvent, ProcessEventType, SecretClass, SensorFile, SensorProcess};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// 32 MB spool cap (`docs/alerting.md` §8).
pub const SPOOL_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// 1 s, 5 s, 30 s, 2 min, 10 min, then park (§8).
pub const RETRY_LADDER_MONO: [u64; 5] = [1_000, 5_000, 30_000, 120_000, 600_000];

/// One drain per 250 ms keeps an idle daemon inside the wakeup budget (ARCHITECTURE §6.9).
const TICK: Duration = Duration::from_millis(250);

/// Agent config directories, relative to `$HOME`, that `sensor-file` watches.
const WATCH_DIRS: [&str; 5] = [".claude", ".codex", ".cursor", ".gemini", ".aider"];

#[derive(Debug)]
pub enum RuntimeError {
    Store { path: PathBuf, error: StoreError },
    Sink { path: PathBuf, error: String },
    Append { error: StoreError },
}

impl std::fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store { path, error } => {
                write!(
                    formatter,
                    "cannot open store at {}: {error}",
                    path.display()
                )
            }
            Self::Sink { path, error } => {
                write!(formatter, "cannot open {}: {error}", path.display())
            }
            Self::Append { error } => write!(formatter, "cannot append event: {error}"),
        }
    }
}

impl std::error::Error for RuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store { error, .. } | Self::Append { error } => Some(error),
            Self::Sink { .. } => None,
        }
    }
}

/// What one run does. [`RunConfig::from_env`] builds the production shape; tests build their
/// own so no real home, socket or data directory is touched.
#[derive(Clone, Debug)]
pub struct RunConfig {
    pub store_path: PathBuf,
    pub alert_path: PathBuf,
    /// Directories watched by one `SensorFile` each. Empty is a valid run.
    pub watch_dirs: Vec<PathBuf>,
    /// `None` runs without an IPC socket (tests); the daemon passes its socket.
    pub socket_path: Option<PathBuf>,
    /// `None` serves until the process is stopped.
    pub run_for: Option<Duration>,
}

impl RunConfig {
    pub fn from_env() -> Self {
        let settings = load_settings();
        let base = data_dir();
        let watch_dirs = std::env::var_os("HOME")
            .map(PathBuf::from)
            .map(|home| {
                WATCH_DIRS
                    .iter()
                    .map(|name| home.join(name))
                    .filter(|dir| dir.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        let socket_path = std::env::var_os("AGENTHOUNDD_SOCKET")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(default_socket_path()));

        Self {
            store_path: base.join("events.db"),
            alert_path: alert_log_path(&settings, &base),
            watch_dirs,
            socket_path,
            run_for: run_lifetime(),
        }
    }
}

/// What the loop did, for `main` and the tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct RunReport {
    pub appended: usize,
}

/// Start the sensors, append what they emit, and drive the delivery loop until `run_for`
/// elapses (or forever when it is `None`).
pub fn run(config: &RunConfig) -> Result<RunReport, RuntimeError> {
    let store = Store::open(&config.store_path).map_err(|error| RuntimeError::Store {
        path: config.store_path.clone(),
        error,
    })?;

    // Readiness first: the socket exists only while the daemon is able to serve.
    let _ipc = config.socket_path.as_deref().and_then(bind_ipc_socket);

    let settings = load_settings();
    let file = FileSink::new(&config.alert_path).map_err(|error| RuntimeError::Sink {
        path: config.alert_path.clone(),
        error,
    })?;
    let spool = BoundedSpool::new(SpoolConfig {
        max_total_bytes: SPOOL_MAX_BYTES,
        retry_ladder: RETRY_LADDER_MONO.to_vec(),
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    });
    // `alerts.digest` comes from settings ("4h", `None` = send immediately); nothing here
    // reads a hard-coded window.
    let mut delivery = DeliveryLoop::new(
        settings.alerts.delivery_manager(spool),
        FileAlertSink { file },
    );

    let (file_tx, file_rx) = mpsc::channel();
    let (process_tx, process_rx) = mpsc::channel();
    let mut files: Vec<SensorFile> = config
        .watch_dirs
        .iter()
        .cloned()
        .map(|dir| SensorFile::new(dir, file_tx.clone()))
        .collect();
    for sensor in &mut files {
        sensor.start();
    }
    let mut process = SensorProcess::new(process_tx);
    process.start();

    let started = Instant::now();
    let deadline = config.run_for.map(|window| started + window);
    let mut appended = 0usize;
    loop {
        appended += drain_files(&file_rx, &store)?;
        appended += drain_processes(&process_rx, &store)?;
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        // Quiet hours need a local wall clock; it is not wired yet, and `None` leaves that
        // check off (digest batching does not depend on it).
        delivery.tick(elapsed, None);

        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            break;
        }
        std::thread::sleep(TICK);
    }

    for sensor in &mut files {
        sensor.stop();
    }
    process.stop();
    Ok(RunReport { appended })
}

/// One event per observation: the file sensor reports a path once and on each stamp change.
fn drain_files(rx: &Receiver<FileEvent>, store: &Store) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(event) = rx.try_recv() {
        store
            .append(&file_event(&event))
            .map_err(|error| RuntimeError::Append { error })?;
        appended += 1;
    }
    Ok(appended)
}

fn drain_processes(rx: &Receiver<ProcessEvent>, store: &Store) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(event) = rx.try_recv() {
        store
            .append(&process_event(&event))
            .map_err(|error| RuntimeError::Append { error })?;
        appended += 1;
    }
    Ok(appended)
}

/// A path change, with its retention class. The sensor polls, so fidelity is `Medium`; it never
/// carries the file's contents (`ADR-0002`).
fn file_event(event: &FileEvent) -> Event {
    let mut out = Event::new(
        EventKind::FileWrite,
        Sensor::File,
        Fidelity::Medium,
        now_ts(),
        mono_now(),
    );
    out.path = Some(event.path.display().to_string());
    out.class = Some(class_name(&event.secret_class).to_string());
    out
}

fn class_name(class: &SecretClass) -> &'static str {
    match class {
        SecretClass::Secret => "secret",
        SecretClass::D1 => "d1",
        SecretClass::D2 => "d2",
        SecretClass::Raw => "raw",
        SecretClass::Incident => "incident",
        SecretClass::Unknown => "unknown",
    }
}

/// An exec or an exit. `comm` is the kernel's name for the image (a truncated `argv[0]`); it
/// stands in for `cmdline[0]` until the exec reader carries argv.
fn process_event(event: &ProcessEvent) -> Event {
    let kind = match event.event_type {
        ProcessEventType::Created | ProcessEventType::Exec | ProcessEventType::Loaded => {
            EventKind::ProcExec
        }
        ProcessEventType::Exited | ProcessEventType::Signaled => EventKind::ProcExit,
    };
    let mut out = Event::new(kind, Sensor::Process, Fidelity::High, now_ts(), mono_now());
    out.proc = Some(Proc {
        pid: event.pid,
        ppid: event.ppid,
        exe: None,
        image_sha256: None,
        cmdline: vec![event.comm.clone()],
        cwd: None,
        lineage: Vec::new(),
        agent: None,
    });
    out
}

/// Monotonic time on one origin, so every event in this process orders consistently.
fn mono_now() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let elapsed = START.get_or_init(Instant::now).elapsed().as_nanos();
    u64::try_from(elapsed).unwrap_or(u64::MAX)
}

/// RFC 3339, UTC, for humans; `mono` is what orders events.
fn now_ts() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

/// The file sink the loop writes to.
struct FileAlertSink {
    file: FileSink,
}

impl AlertSink for FileAlertSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        // A local write failure is worth retrying; a bad path surfaces once the ladder parks it.
        self.file
            .write_alert(envelope)
            .map_err(|_| DeliveryStatus::Retryable)
    }
}

/// Bind the IPC socket. A failure is reported but not fatal: the loop still ingests, and T-130
/// owns the accept loop and its lifecycle.
fn bind_ipc_socket(path: &Path) -> Option<IpcServer> {
    match IpcServer::bind(path) {
        Ok(server) => Some(server),
        Err(error) => {
            eprintln!("agenthoundd: no ipc socket at {}: {error}", path.display());
            None
        }
    }
}

/// `$XDG_RUNTIME_DIR/agenthound/daemon.sock`, else the temp dir.
fn default_socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("agenthound")
        .join("daemon.sock")
}

/// `$XDG_DATA_HOME/agenthound`, else `$HOME/.local/share/agenthound`, else the temp dir.
fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .unwrap_or_else(std::env::temp_dir)
        .join("agenthound")
}

/// Effective settings, or defaults when the config is missing or invalid.
fn load_settings() -> Settings {
    config_path()
        .ok()
        .and_then(|path| Document::load(&path).ok())
        .and_then(|document| document.effective().ok())
        .unwrap_or_default()
}

/// The `alerts.sinks` file sink, else the default local alert log.
fn alert_log_path(settings: &Settings, base: &Path) -> PathBuf {
    if let Some(path) = settings.alerts.sinks.iter().find_map(|sink| match sink {
        Sink::File { path, .. } => Some(path.clone()),
        _ => None,
    }) {
        return PathBuf::from(path);
    }

    base.join("alerts.jsonl")
}

/// How long the skeleton stays up: `AGENTHOUNDD_RUN_MS` for tests, otherwise `None` = serve.
fn run_lifetime() -> Option<Duration> {
    std::env::var("AGENTHOUNDD_RUN_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
}
