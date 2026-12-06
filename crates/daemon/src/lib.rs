//! The daemon run loop, as a library.
//!
//! T-128 moved it out of `main.rs` so `agenthound up` can share it (T-131). It starts
//! `sensor-file` over the agent config directories and `sensor-process`, seals one `Event` per
//! observation, appends it to the SQLite store, and keeps the alert delivery loop from
//! T-042/T-043 running. T-129 put the detector in between: the stored events go through the rule
//! set, and every `Finding` becomes one `AlertEnvelope` in the spool. The IPC socket is bound before any sensor starts, so it stays the
//! readiness signal; serving it is T-130.
//!
//! Lifetime: the loop serves until shutdown. `AGENTHOUNDD_RUN_MS` keeps a bounded run for the
//! idle-budget test (T-112) and is the only way the process exits on its own.

mod api;
pub mod wrapper;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::AtomicI32;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use agenthound_core::ipc::{IpcConnection, Request, Response, Snooze, handle_request_with};

use agenthound_core::settings::{Document, LogLevel, Preset, Privacy, Settings, Sink, config_path};
use agenthound_core::{
    Event, EventKind, Fidelity, Incident, IpcServer, Proc, ProcAgent, Sensor, Status, Store,
    StoreError, Triage,
};
use alert::{
    AgentInfo, AlertEnvelope, AlertSink, BoundedSpool, Confidence, DeliveryLoop, DeliveryStatus,
    FILE_KEEP_SECONDS, FileLimits, FileSink, MachineInfo, PrivacyLevel, RuleRef, Severity, SinkSet,
    SlackSink, SpoolConfig, SubjectInfo, TelegramSink, WebhookSink,
};
use api::{Api, ApiState};
use detect::Finding;
use detect::scoring::{self, DedupeKey, Modifier, Presentation};
use detect::verdict::{EPISODE_IDLE_THRESHOLD, Verdict};
use inventory::posture;
use sensors::{
    ConfigLeafEvent, CredentialValue, FileEvent, NetEvent, NetEventType, ProcessEvent,
    ProcessEventType, SecretClass, SecretReadEvent, SensorConfig, SensorFile, SensorNet,
    SensorProcess, SensorSecrets,
};
use serde_yaml::Value;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// 32 MB spool cap (`docs/alerting.md` §8).
pub const SPOOL_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// 1 s, 5 s, 30 s, 2 min, 10 min, then park (§8).
pub const RETRY_LADDER_MONO: [u64; 5] = [1_000, 5_000, 30_000, 120_000, 600_000];

/// §8's dead-man switch beats once an hour; the run loop's wait is cut short to it so an idle
/// install still pings with nothing else due.
pub const HEARTBEAT_INTERVAL_MONO: u64 = 60 * 60 * 1000;

/// `app.log_level` (T-235): the daemon's stderr threshold, as a rank so a comparison is one load.
/// Info by default; the settings seed it at start and `settings.set` follows it.
static LOG_LEVEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(LOG_INFO);

/// The two `log_level_` tests and the `settings.set` test that moves the threshold take turns:
/// the level is process-wide, like the filter it feeds.
#[cfg(test)]
pub(crate) static LOG_LEVEL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

const LOG_ERROR: u8 = 0;
const LOG_WARN: u8 = 1;
const LOG_INFO: u8 = 2;
const LOG_DEBUG: u8 = 3;
const LOG_TRACE: u8 = 4;

/// The rank `app.log_level` names. Anything above it is not written (T-235).
fn log_rank(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => LOG_ERROR,
        LogLevel::Warn => LOG_WARN,
        LogLevel::Info => LOG_INFO,
        LogLevel::Debug => LOG_DEBUG,
        LogLevel::Trace => LOG_TRACE,
    }
}

/// What the daemon currently writes: `settings.set app.log_level` and the run's first pass both
/// land here, so a running daemon follows the setting like the cord and the profile do.
pub fn set_log_level(level: LogLevel) {
    LOG_LEVEL.store(log_rank(level), std::sync::atomic::Ordering::SeqCst);
}

/// One line, when the level in force allows it.
///
/// Split from stderr on purpose: the only way to test a filter is to read what it produced, so
/// the tests give it a `Vec<u8>` and assert the bytes a user would see.
pub(crate) fn log_to(
    sink: &mut dyn std::io::Write,
    level: LogLevel,
    message: std::fmt::Arguments<'_>,
) {
    if log_rank(level) > LOG_LEVEL.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _ = writeln!(sink, "agenthoundd: {message}");
}

macro_rules! log_warn {
    ($($arg:tt)*) => {
        crate::log_to(
            &mut std::io::stderr(),
            agenthound_core::settings::LogLevel::Warn,
            format_args!($($arg)*),
        )
    };
}

macro_rules! log_info {
    ($($arg:tt)*) => {
        crate::log_to(
            &mut std::io::stderr(),
            agenthound_core::settings::LogLevel::Info,
            format_args!($($arg)*),
        )
    };
}

pub(crate) use log_warn;

/// One drain per 250 ms while a session is open (ARCHITECTURE §6.4's WARM row).
const TICK: Duration = Duration::from_millis(250);
/// The loop's tick while a warm session's agent is quiet (`ARCHITECTURE.md` §6.4: 2 s).
const QUIET_TICK: Duration = Duration::from_secs(2);
/// How long a warm session must go without an exec or a connect from its pids to be quiet (§6.4).
const QUIET_AFTER: Duration = Duration::from_secs(30);

/// The loop's wait when nothing is open: the socket accept and the stop flag are polled, so this
/// is the floor rather than 250 ms (T-183 cut the fixed tick; the remaining 1/s is named in the
/// log because `idle_budget` still sees it).
const IDLE_TICK: Duration = Duration::from_secs(1);

/// §6.7: a one-shot `claude --version` must not start a session.
const WARM_DWELL: Duration = Duration::from_secs(5);

/// §6.4: a session closes on process exit plus 90 s of silence.
const SESSION_SILENCE: Duration = Duration::from_secs(90);
/// T-268: a warm session this long with no process event from the sensor is `process.silent`.
const PROCESS_SILENT_AFTER: Duration = Duration::from_secs(10);
/// The gap name `status.get` and `doctor.report` carry for that state.
const PROCESS_SILENT_GAP: &str = "process.silent";

/// How many pids the net sampler walks: a session's set, never the whole process table (§6.4).
const NET_SESSION_MAX: usize = 64;

/// How many recorded execs keep their exit eligible (T-186). Bounded: one idle run records none,
/// and a session records the processes it holds, never the process table.
const STORED_EXECS_MAX: usize = 512;

/// Agent config directories, relative to `$HOME`, that `sensor-file` watches.
const WATCH_DIRS: [&str; 5] = [".claude", ".codex", ".cursor", ".gemini", ".aider"];

/// Agent settings files the shipped rules name (§1.1), relative to `$HOME`.
/// The files the config sensor diffs. The credential files are watched for AI-REL-002 (T-210):
/// a relay that holds the CLI's token keeps working from there, not from the settings.
const SETTINGS_FILES: [&str; 4] = [
    ".claude/settings.json",
    ".claude/.credentials.json",
    ".codex/config.toml",
    ".codex/auth.json",
];

/// The agent config files a watched project root may hold, by the same relative names the home
/// scan uses (T-229). The two credential files are not here: §3's scope is about the agent's
/// settings, and a project that keeps an auth file under `.claude/` is the home's shape, not a
/// repository's.
const PROJECT_CONFIG_FILES: [&str; 2] = [".claude/settings.json", ".codex/config.toml"];

#[derive(Debug)]
pub enum RuntimeError {
    Store { path: PathBuf, error: StoreError },
    Sink { path: PathBuf, error: String },
    Socket { path: PathBuf, error: String },
    Append { error: StoreError },
    MissingEvent { id: String },
    Encode { error: String },
    UnconfiguredSink { name: String },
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
            Self::Socket { path, error } => {
                write!(
                    formatter,
                    "cannot bind the ipc socket at {}: {error}",
                    path.display()
                )
            }
            Self::Append { error } => write!(formatter, "cannot append event: {error}"),
            Self::MissingEvent { id } => write!(formatter, "cannot read back event {id}"),
            Self::UnconfiguredSink { name } => write!(
                formatter,
                "sink `{name}` is requested but no such sink is configured under alerts.sinks"
            ),
            Self::Encode { error } => write!(formatter, "cannot encode event: {error}"),
        }
    }
}

impl std::error::Error for RuntimeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Store { error, .. } | Self::Append { error } => Some(error),
            Self::Sink { .. }
            | Self::Socket { .. }
            | Self::MissingEvent { .. }
            | Self::Encode { .. }
            | Self::UnconfiguredSink { .. } => None,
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
    /// Agent settings files polled by `sensor-config`. Empty is a valid run.
    pub config_files: Vec<PathBuf>,
    /// Sinks to deliver to, by name (`file`, `slack`, `telegram`, `webhook`). Empty means the
    /// default: the file sink the run already had.
    pub sinks: Vec<String>,
    /// `--no-egress` (`docs/alerting.md` §9): every remote sink and the heartbeat stay off and
    /// only the file sink remains. `alerts.no_egress` ORs with this (T-194).
    pub no_egress: bool,
    /// Home whose persisted inventory report answers `status.get`'s `posture`. `None` reads
    /// `$HOME`; a test points it at a fake home (ADR-0010).
    pub home: Option<PathBuf>,
    /// `None` runs without an IPC socket (tests); the daemon passes its socket.
    pub socket_path: Option<PathBuf>,
    /// A socket that cannot bind is fatal (`agenthound up`, T-131). The daemon binary keeps
    /// running without one, because ingestion matters more than the readiness signal.
    pub socket_required: bool,
    /// `None` serves until the process is stopped.
    pub run_for: Option<Duration>,
}

impl RunConfig {
    pub fn from_env() -> Self {
        let settings = load_settings();
        let base = data_dir();
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let watch_dirs = home
            .as_ref()
            .map(|home| {
                WATCH_DIRS
                    .iter()
                    .map(|name| home.join(name))
                    .filter(|dir| dir.is_dir())
                    .collect()
            })
            .unwrap_or_default();
        let config_files = home.as_deref().map(settings_files).unwrap_or_default();
        let socket_path = std::env::var_os("AGENTHOUNDD_SOCKET")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(default_socket_path()));

        Self {
            store_path: base.join("events.db"),
            alert_path: alert_log_path(&settings, &base),
            watch_dirs,
            config_files,
            sinks: Vec::new(),
            no_egress: false,
            home: None,
            socket_path,
            socket_required: false,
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
    // Everything this process creates — the store, its `-wal`/`-shm` and `alerts.jsonl` — is
    // private to the owner (T-161). Set before the store opens, so SQLite inherits it rather
    // than us racing its lazily created sidecars.
    unsafe { libc::umask(0o077) };
    // A stop request is process-wide, so the flag is cleared for this run and the handlers are
    // installed once (T-165).
    clear_stop_request();
    install_stop_handlers();
    let store = Store::open(&config.store_path).map_err(|error| RuntimeError::Store {
        path: config.store_path.clone(),
        error,
    })?;
    // Before any event exists: `mono` has to start above the chain's head, because the store keeps
    // the chain across restarts (T-145).
    set_mono_origin(store.head_mono());

    // Readiness first: the socket exists only while the daemon is able to serve it, and it is
    // bound non-blocking so the run loop polls it instead of blocking inside `accept` (T-130).
    let ipc = match config.socket_path.as_deref() {
        Some(path) => match bind_ipc_socket(path) {
            Ok(server) => Some(server),
            Err(error) if config.socket_required => {
                return Err(RuntimeError::Socket {
                    path: path.to_path_buf(),
                    error,
                });
            }
            Err(error) => {
                log_warn!("no ipc socket at {}: {error}", path.display());
                None
            }
        },
        None => None,
    };

    let settings = load_settings();
    // T-235: `app.log_level` is the stderr threshold from here on, and `settings.set` moves it
    // under a running daemon (api.rs).
    set_log_level(settings.app.log_level);
    // T-190: ARCHITECTURE §8's retention runs first, before anything reads the store into memory,
    // and again when the earliest surviving row or incident falls due.
    let retention = retention_windows(&settings.storage.retention);
    let mut next_prune = prune_retention(&store, &retention);
    // T-243: the one-time scrub of rows a `T-210`–`T-241` build wrote with a token in them.
    scrub_credential_rows(&store);
    // T-194: one cord, shared by the sink gate, `status.get` and the API that flips it. It starts
    // cut when the flag or `alerts.no_egress` says so.
    let api_state = ApiState::default();
    api_state.set_no_egress(config.no_egress || settings.alerts.no_egress);
    // T-228: §6's floor, from the settings the user already wrote; a sink that chose a level of
    // its own overrides it at delivery.
    api_state.set_default_privacy(privacy_level(settings.alerts.default_privacy));
    // T-230: the profile the loop starts with is the settings' one, and `settings.set` is what
    // moves it from here; without this the loop would read its own default and undo the file.
    api_state.set_preset(settings.detect.preset);
    let cut = api_state.no_egress_flag();
    let mut sinks: Vec<(Option<PrivacyLevel>, Box<dyn AlertSink>)> = Vec::new();
    let requested: Vec<String> = if config.sinks.is_empty() {
        vec!["file".to_string()]
    } else {
        config.sinks.clone()
    };
    for name in &requested {
        let sink = configured_sink(name, &settings, &config.alert_path)?;
        // §6: the sink's own `privacy` when its entry has one; otherwise the default above.
        let privacy = sink_privacy(name, &settings);
        // Only the audit log survives a cut cord (`docs/alerting.md` §9).
        if name == "file" {
            sinks.push((privacy, sink));
        } else {
            sinks.push((
                privacy,
                Box::new(CutSink {
                    inner: sink,
                    cut: Arc::clone(&cut),
                }) as Box<dyn AlertSink>,
            ));
        }
    }
    // T-195: §8's dead-man switch runs when the user set a URL, once an hour, and not at all
    // while the cord is cut (§9) — that check is the run loop's, because the cord can be flipped
    // under a running daemon.
    let heartbeat_url = settings.alerts.heartbeat_url.clone();
    let spool = BoundedSpool::new(SpoolConfig {
        max_total_bytes: SPOOL_MAX_BYTES,
        retry_ladder: RETRY_LADDER_MONO.to_vec(),
        dead_man_interval_mono: heartbeat_url.as_ref().map(|_| HEARTBEAT_INTERVAL_MONO),
        dead_man_url: heartbeat_url,
        dead_man_secret: None,
    });
    // `alerts.digest` comes from settings ("4h", `None` = send immediately); nothing here
    // reads a hard-coded window.
    let mut delivery = DeliveryLoop::new(
        settings.alerts.delivery_manager(spool),
        SinkSet::with_privacy(sinks),
    );
    // T-227: §8.1's aging rides the retention pass — once at start, here, and once each time the
    // deadline below falls due, never on a tick.
    delivery.sink.sweep(api::unix_now());

    let (file_tx, file_rx) = mpsc::channel();
    let (process_tx, process_rx) = mpsc::channel();
    let (config_tx, config_rx) = mpsc::channel();
    let (net_tx, net_rx) = mpsc::channel();
    let mut files: Vec<SensorFile> = config
        .watch_dirs
        .iter()
        .cloned()
        .map(|dir| SensorFile::new(dir, file_tx.clone()))
        .collect();
    // T-183b: the loop sleeps until a sensor reports, a client connects or a deadline passes, so
    // each sensor is handed a sender that rings a pipe the loop is blocked on. One thread turns
    // those sends into pipe writes, and the signal handler writes the same pipe.
    let (wake_tx, wake_rx) = mpsc::channel::<()>();
    let pipe = wake_pipe();
    if let Some((_, write_fd)) = pipe {
        WAKE_FD.store(write_fd, std::sync::atomic::Ordering::SeqCst);
        std::thread::spawn(move || {
            while wake_rx.recv().is_ok() {
                write_wake(write_fd);
            }
        });
    }
    for sensor in &mut files {
        sensor.set_notify(wake_tx.clone());
        sensor.start();
    }
    // T-229: the home's settings files plus the agent config each watched root holds. Only files
    // that exist are watched (T-184: the config sensor reports writes, never reads).
    let mut config_paths = config.config_files.clone();
    config_paths.extend(scope_config_files(&settings));
    config_paths.sort();
    config_paths.dedup();
    // T-260: the daemon's own reads of a watched file (the baseline and each diff) are marked
    // here, and the secret watcher below drops only an access inside that window.
    let self_reads = sensors::sensor_file::SelfReads::default();
    let mut configs = SensorConfig::new(config_paths, config_tx);
    configs.set_self_reads(self_reads.clone());
    // T-259: the endpoint keys and vendor marks come from AI-REL-002's rule, not a second list.
    let (endpoint_keys, vendor_marks) = detect::credential_relay_lists();
    configs.set_credential_rules(sensors::config_sensor::CredentialRules {
        endpoint_keys,
        vendor_marks,
    });
    configs.set_notify(wake_tx.clone());
    configs.start();
    // T-204: probe once at start, so the run uses — and `doctor.report` says — the sources it
    // actually holds. With `CAP_NET_ADMIN` the proc connector replaces the procfs walk.
    let capabilities = sensors::Capabilities::probe();
    api_state.set_capabilities(capabilities);
    let mut process = SensorProcess::new(process_tx);
    process
        .set_connector_source(capabilities.sources().process == sensors::ProcessSource::Connector);
    process.set_notify(wake_tx.clone());
    process.start();
    // T-230: §6.4's network sampling is scoped to the pids this run has seen execute; the sensor
    // starts with an empty set, so an idle run samples nothing. Quiet runs no net thread at all.
    let mut preset = settings.detect.preset;
    let mut net_live = preset != Preset::Quiet;
    let net = SensorNet::new(net_tx);
    if net_live {
        net.start();
    }
    // T-203: a separate watcher for the secret directories, because it wants the reads the
    // config watcher drops (T-184), and it never opens a file: the class comes from the path.
    let (secret_tx, secret_rx) = mpsc::channel();
    let secret_home = config
        .home
        .clone()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_default();
    // T-213: `canary.tokens` are markers this install plants and watches. With none there is
    // no registry, no decoy and no read watcher: a canary nobody planted cannot be touched.
    let canary_base = config
        .store_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let canaries = plant_canaries(&settings, &secret_home, &canary_base);
    let mut secrets = SensorSecrets::new(&secret_home, &settings.scope.projects, secret_tx);
    secrets.set_self_reads(self_reads);
    // §3 `scope.extra`: the paths outside every project root the user added by hand.
    secrets.watch_extra(&settings.scope.extra);
    secrets.watch_decoys(
        &canaries
            .decoys
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>(),
    );
    secrets.set_notify(wake_tx.clone());
    // T-230: Quiet keeps exactly the sources that need no watch beyond the config dirs, and the
    // secret-dir read watcher is not one of them.
    let mut secrets_live = preset != Preset::Quiet;
    if secrets_live {
        secrets.start();
    }
    // T-235: the one line that says which depth profile this run is in, so the level filter has
    // something a `debug`/`info` user can read and a `warn` user does not see.
    log_info!(
        "profile {} — {}",
        profile_name(preset),
        profile_sources(preset, capabilities).join("; ")
    );
    let mut session_pids: Vec<u32> = Vec::new();
    let mut session = Session::default();
    // T-186: `(pid, start time)` of every process this run stored an exec for, so an exit is a
    // row only for one of them and a fork's `Created` and its `Exec` fold into one row.
    let mut stored_execs: VecDeque<(u32, u64)> = VecDeque::new();
    // The sampler is told only when its set actually changes: every call pings the sensor awake.
    let mut sampled: Vec<u32> = Vec::new();
    // T-200: the registry's `comm` → family map also gives the binary set the session uses.
    let agent_families = agent_families();
    let agent_binaries: HashSet<String> = agent_families.keys().cloned().collect();
    // T-187: an agent that was already running is past its dwell, not invisible.
    note_baseline_agents(
        &mut session,
        &mut session_pids,
        &agent_binaries,
        &agent_families,
    );
    // An overrunning sample is a coverage gap, not a quiet success (ARCHITECTURE §6.4).
    let mut gaps: Vec<String> = Vec::new();
    // T-268: process.silent — how long the run has been warm, and how many process events the
    // sensor has delivered since start.
    let mut warm_since: Option<Instant> = None;

    let posture = posture_for(config);
    // §5's remaining methods read the same store the loop appends to, the settings document and
    // the home the inventory walks (T-146). `api_state` was created before the sinks so the gate
    // and the API share one cord flag (T-194).
    // §2.1: the open incidents are read here, once, and then kept current in memory — the status
    // tick below never reads SQLite (§6.9, T-177).
    api_state.load_open(&store);
    api_state.load_allowlist(&store);
    // §6: the mutes the user set, read once — the tick asks the vector, not SQLite (T-222).
    api_state.load_snoozes(&store);
    let api_home = config
        .home
        .clone()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
    let api_base = config
        .store_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(std::env::temp_dir);
    let started = Instant::now();
    let deadline = config.run_for.map(|window| started + window);
    let mut appended = 0usize;
    // T-157: detection owns the only history it needs (`Detection`'s window), so each tick holds
    // nothing but the rows that tick appended.
    // T-215: the rules that read a user decision get it here — the canary registry T-213
    // planted, the agent allowlist and `detect.shadow_agents` (threat-model §5).
    let rule_context = detect::RuleContext {
        canaries: canaries.registry.clone(),
        agent_allowlist: settings.inventory.allow.clone(),
        flag_shadow_agents: matches!(
            settings.detect.shadow_agents,
            agenthound_core::settings::ShadowAgents::Flag
        ),
    };
    // T-232 / ADR-0011 §5: the bundle this install accepted last, re-verified with this build's
    // keys. Nothing here fetches — the fetch is the daemon's network side and is off until a key
    // ships (ADR-0011 §4) — and a refusal keeps whatever was already good: the stored bundle if it
    // still verifies, otherwise the rules this binary shipped with.
    let rules_dir = config
        .store_path
        .parent()
        .map(|dir| dir.join("rules"))
        .unwrap_or_else(|| std::env::temp_dir().join("agenthound-rules"));
    let bundle_keys = detect::bundle::Keys::shipped();
    let (rules_bundle, rules_words) = match detect::bundle::load_verified(&rules_dir, &bundle_keys)
    {
        Ok(Some(bundle)) => {
            let words = format!(
                "{0} {1} ({2})",
                bundle.channel,
                bundle.version,
                bundle.issued_at.get(..10).unwrap_or(&bundle.issued_at)
            );
            (Some(bundle), words)
        }
        Ok(None) if bundle_keys.is_empty() => (
            None,
            format!("shipped with this build ({})", env!("CARGO_PKG_VERSION")),
        ),
        Ok(None) => (None, "shipped with this build".to_string()),
        Err(refusal) => (None, format!("last good kept: {refusal}")),
    };
    api_state.set_rules_bundle(rules_words.clone());
    let mut detection = Detection::new_with_bundle(rule_context, rules_bundle.as_ref());
    let mut alerted: HashSet<String> = HashSet::new();
    let mut dedupe = Dedupe::default();
    // §6: the cards this run has spooled, so a second rule of the same story extends one of them
    // instead of adding a card (T-223).
    let mut merge = Merge::default();
    // §5: the window begins the first time this install runs and is persisted, so a restart
    // continues the seven days instead of starting them again (T-221).
    let mut learn = Learning::since(match store.learn_since(api::unix_now()) {
        Ok(since) => u64::try_from(since).unwrap_or(0),
        Err(error) => {
            log_warn!("the learn window was not read: {error}");
            u64::try_from(api::unix_now()).unwrap_or(0)
        }
    });
    loop {
        // T-230: `detect.preset` is a ceiling this run applies without a restart (ADR-0014 rule
        // 4). `settings.set` hands the change to `ApiState`, and the sensor set follows here.
        let wanted = *api_state.preset();
        if wanted != preset {
            apply_preset(wanted, &net, &mut net_live, &mut secrets, &mut secrets_live);
            preset = wanted;
            log_info!("detect.preset is now {}", profile_name(preset));
        }
        let mut tick_rows: Vec<Value> = Vec::new();
        appended += drain_files(&file_rx, &store, &mut tick_rows, ipc.as_ref())?;
        appended += drain_processes(
            &process_rx,
            &store,
            &mut tick_rows,
            ipc.as_ref(),
            &mut session_pids,
            &mut session,
            &agent_binaries,
            &agent_families,
            &mut stored_execs,
        )?;
        appended += drain_configs(
            &config_rx,
            &store,
            &mut tick_rows,
            ipc.as_ref(),
            &mut session,
        )?;
        appended += drain_secret_reads(
            &secret_rx,
            &store,
            &mut tick_rows,
            ipc.as_ref(),
            &mut session,
            &secret_home,
            &canaries,
        )?;
        // §6.4's second opener: a `hook.tool_use` that arrived over the socket opens a session
        // without a pid, so a tool call reported by a hook makes the next seconds warm.
        while let Some(at) = api_state.take_hook() {
            session.open_from_hook(at);
        }
        // T-214: those rows are the run's rows too. A hook stores its row from the socket, so
        // without this the detectors would never see `urls[]` — which is what AI-CAN-002 reads.
        for event in api_state.take_hook_rows() {
            tick_rows.push(
                serde_yaml::to_value(&event).map_err(|error| RuntimeError::Encode {
                    error: error.to_string(),
                })?,
            );
        }
        // §6.4: the sampler walks a session's pids, and nothing while the session is closed.
        let warm = session.is_warm(Instant::now());
        let now = Instant::now();
        warm_since = if warm { warm_since.or(Some(now)) } else { None };
        update_process_silent(&mut gaps, warm_since, session.process_events, now);
        // ADR-0012 §2: one list for the Agents screen — the wrapper's claims plus the sessions a
        // sensor opened. Published every tick so a closed session leaves the list with the loop,
        // and never stored: a pid is not a fact that outlives its process.
        api_state.set_sensor_sessions(session.live_agents());
        process.set_warm(warm);
        let quiet = warm && session.is_quiet(Instant::now());
        process.set_quiet(quiet);
        net.set_quiet(quiet);
        let sampling = if warm {
            session_pids.clone()
        } else {
            Vec::new()
        };
        if sampling != sampled {
            net.set_session_pids(sampling.clone());
            sampled = sampling;
        }
        appended += drain_net(
            &net_rx,
            &store,
            &mut tick_rows,
            ipc.as_ref(),
            &mut session,
            &mut gaps,
        )?;
        detect_into(
            &mut detection,
            tick_rows,
            &store,
            &mut Gate {
                alerted: &mut alerted,
                dedupe: &mut dedupe,
                learn: &mut learn,
                home: api_home.as_deref(),
                merge: &mut merge,
                session: session.episode_family(),
            },
            &mut delivery,
            &api_state,
        );
        // §5: one "baseline ready" summary per family, the first tick after its window closes.
        for (family, summary) in learn.notices(u64::try_from(api::unix_now()).unwrap_or(0)) {
            log_info!("baseline ready for {family}\n{summary}");
        }
        if let Some(server) = &ipc {
            let mut status = live_status(
                &files,
                &process,
                &configs,
                &net,
                &gaps,
                &StatusFacts {
                    posture: &posture,
                    open_incidents: api_state.open_count(api::unix_now()),
                    preset,
                    capabilities,
                    rules: &rules_words,
                },
            );
            // T-194: the cord is a run-loop fact, not a sensor one.
            status.no_egress = api_state.no_egress();
            // §5: "Learning (day n of 7)" while the window runs (T-221).
            status.learn = learn.line(u64::try_from(api::unix_now()).unwrap_or(0));
            // §6: a muted rule or project is visible while it lasts, with the second it ends
            // (T-222) — the window never has to guess from the last incident.
            status.snoozes = api_state
                .snoozes(api::unix_now())
                .into_iter()
                .map(|entry| Snooze {
                    scope: entry.scope,
                    value: entry.value,
                    reason: entry.reason,
                    until: entry.until,
                })
                .collect();
            // T-202: §2's first-seen rule cannot fire before seven days of observation, so the
            // status carries when the destination table started watching.
            status.first_seen_since = store
                .destination_observation_start(api::unix_now())
                .ok()
                .and_then(|start| OffsetDateTime::from_unix_timestamp(start).ok())
                .and_then(|at| at.format(&Rfc3339).ok());
            server.set_status(status);
            serve_connections(server, &store, &api_home, &api_base, &api_state);
        }
        let elapsed = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        // Quiet hours need a local wall clock; it is not wired yet, and `None` leaves that
        // check off (digest batching does not depend on it).
        delivery.tick(elapsed, None);

        // T-195: §8's dead-man switch. One signed POST an hour — and none while the cord is cut
        // (§9), because a user who asked for no egress did not ask for a heartbeat either.
        if !api_state.no_egress()
            && delivery.manager.spool.check_dead_man_heartbeat_at(elapsed)
            && let Some(url) = delivery.manager.spool.config.dead_man_url.clone()
        {
            let secret = delivery.manager.spool.config.dead_man_secret.clone();
            // The cadence is the hour, not the next tick: a failed POST is exactly what the
            // monitor is there to see, and retrying it every tick would turn one outage into a
            // burst. The next interval is counted from this attempt either way.
            delivery.manager.spool.record_heartbeat_at(elapsed);
            if let Err(status) = alert::send_heartbeat(&url, secret.as_deref()) {
                log_warn!("the heartbeat did not reach {url}: {status:?}");
            }
        }

        // T-190: retention runs when its deadline passes, never on a tick — the wait below is cut
        // short to it, so an idle install touches the store once per due row.
        if next_prune.is_some_and(|due| api::unix_now() >= due) {
            next_prune = prune_retention(&store, &retention);
            delivery.sink.sweep(api::unix_now());
        }

        // SIGTERM/SIGINT leave the loop the same way the deadline does, so the shutdown below
        // removes the socket and its token (T-165).
        if stop_requested() || deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            break;
        }
        // T-183b: no fixed tick. A warm session ticks at §6.4's 250 ms, a spool with entries at
        // 1 s (its retry ladder is due-driven), and otherwise the loop sleeps exactly until the
        // next digest window closes or `run_for` expires — or until a sensor or client rings it.
        let timeout = if warm {
            Some(if quiet { QUIET_TICK } else { TICK })
        } else if !delivery.manager.spool.entries.is_empty()
            || delivery.manager.spool.delivery_incomplete
        {
            Some(IDLE_TICK)
        } else {
            let now_mono = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let flush = delivery
                .manager
                .config
                .digest_window_mono
                .and_then(|window| {
                    delivery
                        .manager
                        .last_digest_mono
                        .values()
                        .map(|opened| opened.saturating_add(window))
                        .min()
                        .map(|due| Duration::from_millis(due.saturating_sub(now_mono)))
                });
            let run_for =
                deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            let prune = next_prune.map(|due| {
                Duration::from_secs(
                    u64::try_from(due.saturating_sub(api::unix_now()))
                        .unwrap_or(0)
                        .max(1),
                )
            });
            let timeout = match (run_for, flush) {
                (Some(run_for), Some(flush)) => Some(run_for.min(flush)),
                (run_for, flush) => run_for.or(flush),
            };
            let timeout = match (timeout, prune) {
                (Some(timeout), Some(prune)) => Some(timeout.min(prune)),
                (timeout, prune) => timeout.or(prune),
            };
            // T-195: the heartbeat is a deadline too, so an install with nothing else due still
            // wakes for its hourly ping instead of sleeping until a sensor rings.
            let heartbeat = delivery
                .manager
                .spool
                .config
                .dead_man_url
                .as_ref()
                .filter(|_| !api_state.no_egress())
                .map(|_| {
                    let interval = delivery
                        .manager
                        .spool
                        .config
                        .dead_man_interval_mono
                        .unwrap_or(HEARTBEAT_INTERVAL_MONO);
                    let last = delivery.manager.spool.dead_man_last_heartbeat;
                    let due = if last == 0 {
                        now_mono
                    } else {
                        last.saturating_add(interval)
                    };
                    Duration::from_millis(due.saturating_sub(now_mono).max(1))
                });
            match (timeout, heartbeat) {
                (Some(timeout), Some(heartbeat)) => Some(timeout.min(heartbeat)),
                (timeout, heartbeat) => timeout.or(heartbeat),
            }
        };
        match (ipc.as_ref(), pipe) {
            (Some(server), Some((read_fd, _))) => {
                wait_for_work(server.listener_fd(), read_fd, timeout);
            }
            (_, Some((read_fd, _))) => wait_for_work(-1, read_fd, timeout),
            _ => std::thread::sleep(timeout.unwrap_or(IDLE_TICK)),
        }
    }

    for sensor in &mut files {
        sensor.stop();
    }
    process.stop();
    configs.stop();
    net.stop();
    if let Some(server) = &ipc {
        server.remove_socket();
    }
    Ok(RunReport { appended })
}

/// `storage.retention.*` as class → days (T-190): the four classes of ARCHITECTURE §8's table,
/// with a window the user set instead of the default. A key the store has no class for is
/// ignored, and so is a window that is not a number of days.
fn retention_windows(configured: &BTreeMap<String, String>) -> BTreeMap<String, i64> {
    let mut windows = BTreeMap::new();
    for (key, value) in configured {
        let folded: String = key
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        let class = match folded.as_str() {
            "incident" | "incidents" => "incident",
            "d1d2" => "d1d2",
            "d3d4" => "d3d4",
            "raw" | "rawfileread" => "raw_file_read",
            _ => continue,
        };
        let Some(days) = parse_window(value) else {
            continue;
        };
        windows.insert(class.to_string(), days);
    }
    windows
}

/// `"30d"`, `"90"`, `"7 days"` — ARCHITECTURE §8 counts retention in days.
fn parse_window(value: &str) -> Option<i64> {
    let text = value.trim().to_ascii_lowercase();
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    let days: i64 = text[..split].parse().ok()?;
    match text[split..].trim() {
        "" | "d" | "day" | "days" => Some(days),
        _ => None,
    }
}

/// T-190: one retention pass. The daemon runs it at start and again when the next row falls due;
/// it returns that unix second, so the loop can sleep until it instead of pruning on a tick.
fn prune_retention(store: &Store, retention: &BTreeMap<String, i64>) -> Option<i64> {
    match store.prune_at_unix(api::unix_now(), retention) {
        Ok(report) => {
            if report.rows() > 0 {
                log_info!(
                    "retention removed {} rows, {} incidents and {} triage entries",
                    report.events,
                    report.incidents,
                    report.triage
                );
            }
            report.next_due
        }
        Err(error) => {
            log_warn!("retention did not run: {error}");
            None
        }
    }
}

/// `comm` → family for every shipped `rules/agents/*.toml` binary (T-200): the registry that
/// also decides which values start a session.
fn agent_families() -> BTreeMap<String, String> {
    let mut families = BTreeMap::new();
    for signature in inventory::signature::default_signatures() {
        for binary in signature.binaries {
            families
                .entry(binary)
                .or_insert_with(|| signature.family.clone());
        }
    }
    families
}

/// T-282: the signatures and the home a process's install path is matched against.
fn agent_registry() -> &'static (Vec<inventory::signature::Signature>, PathBuf) {
    static REGISTRY: std::sync::OnceLock<(Vec<inventory::signature::Signature>, PathBuf)> =
        std::sync::OnceLock::new();
    REGISTRY.get_or_init(|| {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        (inventory::signature::default_signatures(), home)
    })
}

/// The path a process runs from: `/proc/<pid>/exe` when readable (the user's own processes),
/// else argv[0] of its cmdline.
fn process_exe(pid: u32) -> Option<String> {
    if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/exe")) {
        let text = path.display().to_string();
        return Some(text.trim_end_matches(" (deleted)").to_string());
    }
    let raw = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let first = raw.split(|byte| *byte == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf8_lossy(first).into_owned())
}

/// T-282: whether this process is the agent its comm names. A registry comm is enough, unless a
/// family marks it generic (`agent`): then the executable path has to be the family's install,
/// so a system helper that shares the name is nobody's agent.
fn is_agent_process(comm: &str, pid: u32) -> bool {
    let (signatures, home) = agent_registry();
    if !inventory::signature::is_generic_comm(signatures, comm) {
        return true;
    }
    let exe = process_exe(pid);
    inventory::signature::match_agent_family(signatures, comm, exe.as_deref(), home).is_some()
}

/// T-261: the instant an agent really started, from its `/proc/<pid>/stat` start time (clock
/// ticks since boot). The procfs poll first sees a new pid up to `IDLE_INTERVAL` after it starts,
/// so §6.7's dwell is counted from here rather than from the tick that saw it.
fn agent_start(now: Instant, start_ticks: u64) -> Instant {
    let uptime = std::fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .next()
                .and_then(|field| field.parse::<f64>().ok())
        });
    // SAFETY: sysconf is a plain query with no pointers; a failure returns -1 and is handled.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    let clk_tck = if ticks > 0 { ticks as f64 } else { 100.0 };
    agent_start_instant(now, start_ticks, uptime, clk_tck)
}

/// The pure half of [`agent_start`]: an agent that started `age` seconds before `now` gets
/// `now - age`. A start in the future, a zero start time, or an unreadable uptime give `now`,
/// so the result is never later than `now`.
fn agent_start_instant(
    now: Instant,
    start_ticks: u64,
    uptime_secs: Option<f64>,
    clk_tck: f64,
) -> Instant {
    let Some(uptime) = uptime_secs else {
        return now;
    };
    if start_ticks == 0 || clk_tck.is_nan() || clk_tck <= 0.0 {
        return now;
    }
    let age = uptime - start_ticks as f64 / clk_tck;
    if !age.is_finite() || age <= 0.0 {
        return now;
    }
    now.checked_sub(Duration::from_secs_f64(age)).unwrap_or(now)
}

/// T-187: an agent already running when the daemon starts has outlived §6.7's dwell — it
/// started before this run — so the baseline scan opens its session instead of treating it as
/// "no news". Without this, an agent that was already up never had a session and its children
/// were never recorded.
fn note_baseline_agents(
    session: &mut Session,
    session_pids: &mut Vec<u32>,
    agent_binaries: &HashSet<String>,
    agent_families: &BTreeMap<String, String>,
) {
    let now = Instant::now();
    let table = sensors::read_proc_table();
    let ppids: BTreeMap<u32, u32> = table.iter().map(|info| (info.pid, info.ppid)).collect();
    for info in &table {
        if !agent_binaries.contains(&info.comm) {
            continue;
        }
        if !is_agent_process(&info.comm, info.pid) {
            continue;
        }
        // T-284: an agent that was already running is as old as its process, not as old as this
        // run — the Agents screen's "Running for" reads it — and never younger than §6.7's dwell,
        // so its session opens at once as before.
        let started = agent_start(now, info.start_time).min(now - WARM_DWELL);
        session.note_agent(info.pid, started);
        // T-282: the parent edges up from the agent, so a child of an agent that was already
        // running folds into its root instead of listing as a session of its own.
        let mut cursor = info.pid;
        for _ in 0..LINEAGE_HOPS {
            let Some(parent) = ppids.get(&cursor).copied() else {
                break;
            };
            session.note_parent(cursor, parent);
            if parent == 0 {
                break;
            }
            cursor = parent;
        }
        // T-268: a baseline agent's tree is sampled like one that exec'd in this run. The
        // sampler walks `session_pids`, so an agent it never lists has no egress row.
        if !session_pids.contains(&info.pid) {
            if session_pids.len() >= NET_SESSION_MAX {
                session_pids.remove(0);
            }
            session_pids.push(info.pid);
        }
        // ADR-0012 §2: a `direct` session row names its family, but this is a starting state,
        // not an exec: it must not make every descendant of the agent inherit a family that
        // no exec event ever established.
        if let Some(family) = agent_families.get(&info.comm) {
            session.note_starting_family(info.pid, family.clone());
        }
    }
}

/// ARCHITECTURE §6.4's session, as this run loop keeps it.
///
/// An agent binary's exec opens a session after §6.7's 5 s dwell, and 90 s of silence closes it.
/// While closed the run loop records no non-agent process and the net sampler walks nothing, which
/// is the whole of §6.4's battery win (T-183).
/// One exec from a pending agent's line, held until §6.7's dwell decides (T-187).
struct HeldExec {
    event: ProcessEvent,
    /// The pending agent at the top of its line: if that agent exits inside the dwell, the exec
    /// is dropped with it.
    agent: u32,
    /// The family the line resolved to when it happened (T-200), kept so a held row still says
    /// which agent it belongs to when it is finally stored.
    family: Option<String>,
}

/// One row to append: the event and the agent family its lineage resolves to (T-200).
struct QueuedRow {
    event: ProcessEvent,
    family: Option<String>,
}

/// Execs held during a dwell (T-187), and the pid graph that attributes one to an agent. Both
/// bounded: an idle run holds nothing.
const HELD_EXEC_MAX: usize = 256;
const PARENT_MAX: usize = 512;
/// How far up the pid graph an exec may climb to find its agent.
const LINEAGE_HOPS: usize = 8;

#[derive(Default)]
struct Session {
    /// T-268: process events the sensor has delivered since start, for `process.silent`.
    process_events: usize,
    /// Agent pids this run has seen, with when it first saw them (the dwell's clock).
    agents: BTreeMap<u32, Instant>,
    /// The last exec of a process in the session line, or connect or egress of a session pid.
    /// The dwell and a merely live agent never set it (§6.4 WARM-quiet).
    last_activity: Option<Instant>,
    /// When the session last became warm; cleared when it closes, so a new episode starts anew.
    warmed_at: Option<Instant>,
    /// While set and in the future, a session that has closed is still warm for §6.4's 90 s.
    warm_until: Option<Instant>,
    /// The first seconds of a pending agent's line (T-187): §6.7's dwell gates network
    /// sampling, not the record, so these are stored when the session opens.
    held: Vec<HeldExec>,
    /// `pid → ppid` for the processes this run has seen, so an exec can be attributed to an
    /// agent ancestor rather than only to its immediate parent.
    parents: BTreeMap<u32, u32>,
    /// Insertion order of `parents`, so the map stays bounded.
    parent_order: VecDeque<u32>,
    /// `pid → comm`, so an exec row carries §1.1's `proc.lineage` — the executable basenames
    /// from init downward — without a second `/proc` walk per row (T-208).
    comms: BTreeMap<u32, String>,
    /// `pid → family` for the processes whose line resolves to an agent (T-200): the rule's
    /// registry names the agent's own exec, and everything it starts inherits it.
    families: BTreeMap<u32, String>,
    /// `pid → family` for an agent that was already running when this loop started (ADR-0012 §2).
    /// Kept apart from `families` on purpose: no exec established the attribution, so it labels a
    /// session row and is never inherited by a child.
    starting_families: BTreeMap<u32, String>,
    /// `pid → install` for the package managers that started an install (T-207): the tracked
    /// tree of a postinstall is that pid's descendants.
    installs: BTreeMap<u32, Install>,
}

/// §1.1's `pkg.install` (T-207): one package manager's install, as the exec that started it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Install {
    manager: String,
    name: String,
}

/// The package managers this run recognises, and the subcommands that mean "install": a
/// `cargo build` is not an install and must not open an episode.
const INSTALL_MANAGERS: [&str; 6] = ["npm", "pnpm", "yarn", "pip", "pip3", "cargo"];
const INSTALL_SUBCOMMANDS: [&str; 4] = ["install", "i", "add", "ci"];
/// The lifecycle hooks a package can run, in npm's vocabulary (§1.1's `pkg.script`).
const LIFECYCLE_HOOKS: [&str; 5] = [
    "preinstall",
    "postinstall",
    "prepare",
    "prepublish",
    "preuninstall",
];

impl Session {
    fn note_agent(&mut self, pid: u32, now: Instant) {
        self.agents.entry(pid).or_insert(now);
    }

    /// An exec in the session line, or a connect or egress of a session pid (§6.4).
    fn note_activity(&mut self, now: Instant) {
        self.last_activity = Some(now);
    }

    fn note_exit(&mut self, pid: u32) {
        self.agents.remove(&pid);
        self.starting_families.remove(&pid);
        self.installs.remove(&pid);
        // T-187: an agent that exits inside its dwell takes its first seconds with it.
        self.held.retain(|held| held.agent != pid);
    }

    /// Remember one edge of the pid graph, bounded by `PARENT_MAX`.
    fn note_parent(&mut self, pid: u32, ppid: u32) {
        if self.parents.insert(pid, ppid).is_some() {
            return;
        }
        if self.parent_order.len() >= PARENT_MAX
            && let Some(oldest) = self.parent_order.pop_front()
        {
            self.parents.remove(&oldest);
            self.families.remove(&oldest);
            self.comms.remove(&oldest);
        }
        self.parent_order.push_back(pid);
    }

    /// Remember the kernel's name for a pid; bounded by the same order as `parents`.
    fn note_comm(&mut self, pid: u32, comm: &str) {
        self.comms.insert(pid, comm.to_string());
    }

    /// §1.1's `proc.lineage`: the executable basenames from init downward, `"?"` where the walk
    /// has no name. `comm` is the kernel's name for the image, settled at exec — which is what
    /// lets AI-MCP-001 see the MCP server above an uploading child (T-208).
    fn lineage(&self, ppid: u32) -> Vec<String> {
        let mut names = Vec::new();
        let mut cursor = Some(ppid);
        for _ in 0..LINEAGE_HOPS {
            let Some(pid) = cursor else { break };
            if pid == 0 {
                break;
            }
            names.push(
                self.comms
                    .get(&pid)
                    .cloned()
                    .unwrap_or_else(|| "?".to_string()),
            );
            cursor = self.parents.get(&pid).copied();
        }
        names.reverse();
        names
    }

    /// T-200: the family `pid` belongs to, from its own exec or an ancestor's.
    fn note_starting_family(&mut self, pid: u32, family: String) {
        self.starting_families.insert(pid, family);
    }

    fn note_family(&mut self, pid: u32, family: String) {
        self.families.insert(pid, family);
    }

    /// The family the process behind `ppid` carries, walking up at most `LINEAGE_HOPS` edges —
    /// a descendant of an agent carries its family, a stranger's carries none.
    /// ADR-0012 §2: the agents this loop has open right now, as `sessions.list` shows the ones a
    /// sensor found — the mode there is `direct`, because no wrapper claimed them.
    fn live_agents(&self) -> Vec<(u32, String, i64, usize)> {
        let now = Instant::now();
        let mut folded: BTreeMap<u32, usize> = BTreeMap::new();
        for pid in self.agents.keys() {
            let root = self.root_of(*pid);
            if root != *pid {
                *folded.entry(root).or_default() += 1;
            }
        }
        self.agents
            .iter()
            .filter(|(pid, _)| self.root_of(**pid) == **pid)
            .map(|(pid, first)| {
                let since = now.saturating_duration_since(*first).as_secs();
                (
                    *pid,
                    self.agent_family(*pid).unwrap_or_default(),
                    api::unix_now().saturating_sub(i64::try_from(since).unwrap_or(0)),
                    folded.get(pid).copied().unwrap_or(0),
                )
            })
            .collect()
    }

    fn agent_family(&self, pid: u32) -> Option<String> {
        self.families
            .get(&pid)
            .or_else(|| self.starting_families.get(&pid))
            .cloned()
    }

    /// T-282: the agent root `pid` belongs to — the topmost ancestor (within `LINEAGE_HOPS`)
    /// that is a live agent of the same family. An Electron app's zygote, gpu and utility
    /// processes all carry the app's comm; they are its children, not sessions of their own.
    fn root_of(&self, pid: u32) -> u32 {
        let family = self.agent_family(pid);
        let mut root = pid;
        let mut cursor = pid;
        for _ in 0..LINEAGE_HOPS {
            let Some(parent) = self.parents.get(&cursor).copied() else {
                break;
            };
            if parent == 0 {
                break;
            }
            if self.agents.contains_key(&parent) && self.agent_family(parent) == family {
                root = parent;
            }
            cursor = parent;
        }
        root
    }

    fn family_of(&self, ppid: u32) -> Option<String> {
        let mut cursor = Some(ppid);
        for _ in 0..LINEAGE_HOPS {
            let pid = cursor?;
            if let Some(family) = self.families.get(&pid) {
                return Some(family.clone());
            }
            cursor = self.parents.get(&pid).copied();
        }
        None
    }

    /// T-207: remember the pid that started an install, so its descendants are the tracked tree.
    fn note_install(&mut self, pid: u32, install: Install) {
        self.installs.insert(pid, install);
    }

    /// The install `ppid` descends from, if any: walks up at most `LINEAGE_HOPS` edges.
    fn install_of(&self, ppid: u32) -> Option<(u32, Install)> {
        let mut cursor = Some(ppid);
        for _ in 0..LINEAGE_HOPS {
            let pid = cursor?;
            if let Some(install) = self.installs.get(&pid) {
                return Some((pid, install.clone()));
            }
            cursor = self.parents.get(&pid).copied();
        }
        None
    }

    /// The live install a read belongs to, if one is running. A read has no pid (inotify names
    /// the path), so the row is attributed to the install it happened under.
    fn any_install(&self) -> Option<(u32, Install)> {
        self.installs
            .iter()
            .next()
            .map(|(pid, install)| (*pid, install.clone()))
    }

    /// The pending agent `ppid` descends from, if any: walks up at most `LINEAGE_HOPS` edges.
    fn ancestor_agent(&self, ppid: u32) -> Option<u32> {
        let mut cursor = Some(ppid);
        for _ in 0..LINEAGE_HOPS {
            let pid = cursor?;
            if self.agents.contains_key(&pid) {
                return Some(pid);
            }
            cursor = self.parents.get(&pid).copied();
        }
        None
    }

    fn hold(&mut self, event: ProcessEvent, agent: u32, family: Option<String>) {
        if self.held.len() >= HELD_EXEC_MAX {
            self.held.remove(0);
        }
        self.held.push(HeldExec {
            event,
            agent,
            family,
        });
    }

    fn take_held(&mut self) -> Vec<HeldExec> {
        std::mem::take(&mut self.held)
    }

    /// §6.4's second opener: a `hook.tool_use` opens the session without a pid. The hook is the
    /// only witness of the tool call, so it holds the same 90 s of silence an agent's exit does,
    /// and never shortens a window another opener already set.
    fn open_from_hook(&mut self, at: Instant) {
        let until = at + SESSION_SILENCE;
        self.warm_until = Some(self.warm_until.map_or(until, |open| open.max(until)));
    }

    /// `true` once an agent has outlived §6.7's dwell, and for 90 s after the last agent went
    /// quiet. Only a live, dwelled agent slides the window, so a one-shot `claude --version` opens
    /// nothing and a closed session still expires.
    /// §6: the family of the agent this run last saw, for a firing whose rows carry no process of
    /// their own — a `config.change` row names no pid, so its story is the running agent's
    /// (T-223). `None` before any agent was seen.
    fn episode_family(&self) -> Option<&str> {
        self.agents
            .keys()
            .next_back()
            .and_then(|pid| self.families.get(pid))
            .map(String::as_str)
    }

    fn is_warm(&mut self, now: Instant) -> bool {
        let dwelt = self
            .agents
            .values()
            .any(|since| now.duration_since(*since) >= WARM_DWELL);
        if dwelt {
            self.warm_until = Some(now + SESSION_SILENCE);
        }
        let warm = dwelt || self.warm_until.is_some_and(|until| now < until);
        if warm {
            self.warmed_at.get_or_insert(now);
        } else {
            self.warmed_at = None;
        }
        warm
    }

    /// §6.4 WARM-quiet: warm, and no exec or connect from the session for 30 s. The clock starts
    /// at the later of the session's last activity and the moment it warmed, so an agent that is
    /// merely alive, or a dwell that keeps the session warm, never ends the quiet. Call
    /// `is_warm` first in the same tick: it is what records when the session warmed.
    fn is_quiet(&self, now: Instant) -> bool {
        let Some(warmed) = self.warmed_at else {
            return false;
        };
        let since = self.last_activity.map_or(warmed, |last| last.max(warmed));
        now.duration_since(since) >= QUIET_AFTER
    }
}

#[cfg(test)]
mod quiet_tests {
    use super::*;

    /// A session whose agent (pid 7) has outlived the dwell, observed at `base + 6 s`.
    fn warm_session(base: Instant) -> Session {
        let mut session = Session::default();
        session.note_agent(7, base);
        assert!(session.is_warm(base + Duration::from_secs(6)));
        session
    }

    /// T-271 positive: an alive agent with no exec or connect for 30 s is quiet, counted from the
    /// moment the session warmed. Being alive is not activity.
    #[test]
    fn quiet_after_30s_with_an_alive_agent_and_no_activity() {
        let base = Instant::now();
        let mut session = warm_session(base);
        assert!(!session.is_quiet(base + Duration::from_secs(20)));
        assert!(session.is_warm(base + Duration::from_secs(35)));
        assert!(session.is_quiet(base + Duration::from_secs(36)));
    }

    /// T-271: the dwell check alone, called every second while the agent lives, never ends quiet.
    #[test]
    fn quiet_dwell_check_alone_never_ends_quiet() {
        let base = Instant::now();
        let mut session = warm_session(base);
        for second in 7..=60 {
            let now = base + Duration::from_secs(second);
            assert!(session.is_warm(now), "still warm at {second} s");
        }
        assert!(session.last_activity.is_none());
        assert!(session.is_quiet(base + Duration::from_secs(60)));
    }

    /// T-271 negative: an exec at 29 s restarts the 30 s, so 31 s is not quiet.
    #[test]
    fn quiet_exec_at_29s_is_not_quiet_at_31s() {
        let base = Instant::now();
        let mut session = warm_session(base);
        session.note_activity(base + Duration::from_secs(29));
        assert!(session.is_warm(base + Duration::from_secs(31)));
        assert!(!session.is_quiet(base + Duration::from_secs(31)));
        assert!(session.is_quiet(base + Duration::from_secs(59)));
    }

    /// T-271: a connect (activity) ends a quiet period; the next 30 s of silence restore it.
    #[test]
    fn quiet_connect_ends_quiet() {
        let base = Instant::now();
        let mut session = warm_session(base);
        assert!(session.is_quiet(base + Duration::from_secs(40)));
        session.note_activity(base + Duration::from_secs(40));
        assert!(session.is_warm(base + Duration::from_secs(50)));
        assert!(!session.is_quiet(base + Duration::from_secs(50)));
        assert!(session.is_quiet(base + Duration::from_secs(70)));
    }

    /// Not warm means not quiet: a session that never saw an agent is never quiet.
    #[test]
    fn quiet_needs_a_warm_session() {
        let base = Instant::now();
        let mut session = Session::default();
        assert!(!session.is_warm(base + Duration::from_secs(120)));
        assert!(!session.is_quiet(base + Duration::from_secs(120)));
    }
}

#[cfg(test)]
mod agent_start_tests {
    use super::*;

    /// T-261 positive: a start 3 s before the uptime reading is counted 3 s back, not from now.
    #[test]
    fn agent_start_counts_the_dwell_from_the_real_start() {
        let now = Instant::now();
        // uptime 1000 s, started at tick 997 s * 100 Hz: 3 s old.
        let got = agent_start_instant(now, 99_700, Some(1000.0), 100.0);
        let back = now.duration_since(got).as_secs_f64();
        assert!((back - 3.0).abs() < 0.001, "expected 3 s back, got {back}");
    }

    /// T-261 negative: a start time in the future, a zero start, or an unreadable uptime all
    /// give `now`, so the agent is never dated later than the tick that saw it.
    #[test]
    fn agent_start_never_later_than_now() {
        let now = Instant::now();
        // started 5 s after the uptime reading: in the future.
        assert_eq!(agent_start_instant(now, 100_500, Some(1000.0), 100.0), now);
        assert_eq!(agent_start_instant(now, 0, Some(1000.0), 100.0), now);
        assert_eq!(agent_start_instant(now, 99_700, None, 100.0), now);
        assert_eq!(agent_start_instant(now, 99_700, Some(1000.0), 0.0), now);
    }
}

#[cfg(test)]
mod idle_gating_tests {
    use super::*;
    use agenthound_core::Store;

    fn agent_set(names: &[&str]) -> HashSet<String> {
        names.iter().map(|name| (*name).to_string()).collect()
    }

    fn process(
        pid: u32,
        comm: &str,
        start_time: u64,
        event_type: ProcessEventType,
    ) -> ProcessEvent {
        ProcessEvent {
            pid,
            ppid: 1,
            comm: comm.to_string(),
            state: sensors::ProcessState::Running,
            event_type,
            timestamp: Instant::now(),
            start_time,
        }
    }

    fn exec(pid: u32, comm: &str) -> ProcessEvent {
        process(pid, comm, 0, ProcessEventType::Exec)
    }

    /// §6.7: a one-shot agent command must not open a session, and §6.4: a closed one stays warm
    /// for 90 s of silence.
    #[test]
    fn idle_gating_dwell_opens_a_session_and_silence_closes_it() {
        let base = Instant::now();
        let mut session = Session::default();

        session.note_agent(7, base);
        assert!(
            !session.is_warm(base + Duration::from_secs(1)),
            "inside the dwell"
        );
        assert!(
            session.is_warm(base + Duration::from_secs(6)),
            "an agent that outlives the 5 s dwell opens the session"
        );

        session.note_exit(7);
        assert!(
            session.is_warm(base + Duration::from_secs(90)),
            "90 s of silence after the agent keeps it warm"
        );
        assert!(
            !session.is_warm(base + Duration::from_secs(200)),
            "past 90 s of silence the session is closed"
        );
    }

    #[test]
    fn idle_gating_a_one_shot_agent_command_opens_nothing() {
        let base = Instant::now();
        let mut session = Session::default();
        session.note_agent(8, base);
        session.note_exit(8);
        assert!(!session.is_warm(base + Duration::from_secs(1)));
        assert!(!session.is_warm(base + Duration::from_secs(30)));
    }

    /// T-206: §6.4's second opener. A `hook.tool_use` opens the session with no agent process
    /// in the tree, and it closes on the same 90 s of silence.
    #[test]
    fn hook_a_tool_use_opens_a_session_without_a_pid() {
        let base = Instant::now();
        let mut session = Session::default();
        assert!(!session.is_warm(base), "nothing has opened it");

        session.open_from_hook(base);
        assert!(
            session.is_warm(base + Duration::from_secs(1)),
            "the hook opened the session"
        );
        assert!(
            session.is_warm(base + Duration::from_secs(89)),
            "it holds §6.4's 90 s of silence"
        );
        assert!(
            !session.is_warm(base + Duration::from_secs(200)),
            "and closes when the silence outlives it"
        );
    }

    /// The user's IDLE agreement: outside a session only an agent binary's exec is recorded.
    #[test]
    fn idle_gating_stores_an_agent_exec_and_drops_a_stranger() {
        let dir = std::env::temp_dir().join(format!("ah-idle-gating-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut session = Session::default();
        let agents = agent_set(&["claude"]);
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        tx.send(exec(41, "claude")).unwrap();
        tx.send(exec(42, "ls")).unwrap();
        let appended = drain_processes(
            &rx,
            &store,
            &mut rows,
            None,
            &mut pids,
            &mut session,
            &agents,
            &agent_families(),
            &mut execs,
        )
        .unwrap();

        assert_eq!(
            appended, 1,
            "the stranger's exec is not recorded while IDLE"
        );
        assert_eq!(pids, vec![41], "and it is not handed to the net sampler");
        let stored = store.read_all().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(
            stored[0].proc.as_ref().map(|proc| proc.pid),
            Some(41),
            "only the agent's exec is in the store"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-186: a fork and the exec that follows it are one process, so they are one row — the
    /// image it ended up as, not the one it was cloned from.
    #[test]
    fn idle_gating_folds_a_forks_created_and_its_exec_into_one_row() {
        let dir = std::env::temp_dir().join(format!("ah-idle-fold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut session = Session::default();
        let agents = agent_set(&["claude"]);
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        // A warm session (the agent outlived the dwell), then a tool it runs is forked
        // (`Created`) and execs (`Exec`) — the same pid and start time, two events.
        session.note_agent(60, Instant::now() - Duration::from_secs(10));
        tx.send(process(61, "bash", 900, ProcessEventType::Created))
            .unwrap();
        tx.send(process(61, "python", 900, ProcessEventType::Exec))
            .unwrap();
        let appended = drain_processes(
            &rx,
            &store,
            &mut rows,
            None,
            &mut pids,
            &mut session,
            &agents,
            &agent_families(),
            &mut execs,
        )
        .unwrap();

        assert_eq!(
            appended, 1,
            "a Created and the Exec that replaces it are one row"
        );
        let stored = store.read_all().unwrap();
        let forked = stored
            .iter()
            .filter(|event| event.proc.as_ref().is_some_and(|proc| proc.pid == 61))
            .collect::<Vec<_>>();
        assert_eq!(
            forked.len(),
            1,
            "a Created and the Exec that replaces it are one exec, not two rows"
        );
        assert_eq!(
            forked[0].proc.as_ref().unwrap().cmdline,
            vec!["python".to_string()],
            "the row carries the image the process exec'd, not the one it was cloned from"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-186 (negative): an exit is a row only for a process this run recorded an exec for; the
    /// contrast half shows the same exit stored once its exec is.
    #[test]
    fn idle_gating_stores_no_exit_for_a_process_it_never_recorded() {
        let dir = std::env::temp_dir().join(format!("ah-idle-exit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open(dir.join("events.db")).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut session = Session::default();
        let agents = agent_set(&["claude"]);
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        tx.send(process(70, "bash", 700, ProcessEventType::Exited))
            .unwrap();
        let appended = drain_processes(
            &rx,
            &store,
            &mut rows,
            None,
            &mut pids,
            &mut session,
            &agents,
            &agent_families(),
            &mut execs,
        )
        .unwrap();
        assert_eq!(appended, 0, "a stranger's exit is nothing to record");
        assert!(
            store.read_all().unwrap().is_empty(),
            "no row for a process nothing recorded"
        );

        tx.send(exec(71, "claude")).unwrap();
        tx.send(process(71, "claude", 0, ProcessEventType::Exited))
            .unwrap();
        let appended = drain_processes(
            &rx,
            &store,
            &mut rows,
            None,
            &mut pids,
            &mut session,
            &agents,
            &agent_families(),
            &mut execs,
        )
        .unwrap();
        assert_eq!(
            appended, 2,
            "the recorded process's own exit is a row, as before"
        );
        assert_eq!(store.read_all().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-187 drives real processes: a temp dir with a home, a helper compiled from the host's
    /// `/bin/sh` under the name of an agent, and the sensor's own `observe` over `read_proc_table`.
    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ah-idle-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_home(dir: &Path) -> PathBuf {
        let home = dir.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{\"model\":\"x\"}\n").unwrap();
        std::fs::write(
            home.join(".codex/config.toml"),
            "sandbox_mode = \"workspace-write\"\n",
        )
        .unwrap();
        home
    }

    /// The host's shell under an agent's name: a real image whose `comm` the registry matches.
    /// The name is per test, because the sensor reads the whole host `/proc` and a sibling
    /// test's helper — or a real `claude` — must not open this session.
    fn agent_helper(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::copy("/bin/sh", &path).expect("copy /bin/sh as the fake agent");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[allow(clippy::too_many_arguments)]
    fn drain(
        rx: &Receiver<ProcessEvent>,
        store: &Store,
        pids: &mut Vec<u32>,
        session: &mut Session,
        execs: &mut VecDeque<(u32, u64)>,
        rows: &mut Vec<Value>,
        agents: &HashSet<String>,
    ) -> usize {
        let families = agent_families();
        drain_processes(
            rx, store, rows, None, pids, session, agents, &families, execs,
        )
        .unwrap()
    }

    /// The `proc.exec` rows for `ppid`'s children: the host starts processes of its own during a
    /// test, so the assertions are scoped to the fake agent's line.
    fn stored_children(store: &Store, ppid: u32) -> Vec<Event> {
        store
            .read_all()
            .unwrap()
            .into_iter()
            .filter(|event| {
                event.kind == EventKind::ProcExec
                    && event.proc.as_ref().is_some_and(|proc| proc.ppid == ppid)
            })
            .collect()
    }

    /// Does this row's `cmdline` start with `comm`? The row carries the exec's argv (T-208),
    /// whose first element is the path it was run as — the kernel's `comm` is that basename.
    fn cmdline_names(proc: &Proc, comm: &str) -> bool {
        proc.cmdline.first().is_some_and(|first| {
            Path::new(first)
                .file_name()
                .map(|name| name.to_string_lossy() == comm)
                .unwrap_or_else(|| first == comm)
        })
    }

    fn stored_comm(store: &Store, comm: &str) -> Vec<Event> {
        store
            .read_all()
            .unwrap()
            .into_iter()
            .filter(|event| {
                event.kind == EventKind::ProcExec
                    && event
                        .proc
                        .as_ref()
                        .is_some_and(|proc| cmdline_names(proc, comm))
            })
            .collect()
    }

    /// T-187 (positive): §6.7's dwell gates network sampling, not the record — a child `claude`
    /// starts at t=0 is held, then stored when the session opens five seconds later.
    #[test]
    fn idle_gating_holds_an_agents_child_through_the_dwell() {
        let dir = temp_dir("dwell");
        let home = fake_home(&dir);
        let agent = agent_helper(&dir, "claude-dwell");
        let store = Store::open(dir.join("events.db")).unwrap();
        let agents = agent_set(&["claude-dwell"]);
        let (tx, rx) = mpsc::channel();
        let sensor = sensors::SensorProcess::new(tx);
        sensor.observe(&sensors::read_proc_table()); // the baseline seed, as in a real run
        let mut session = Session::default();
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        let mut child = std::process::Command::new(&agent)
            .args(["-c", "sleep 6; true"])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the fake agent");
        let agent_pid = child.id();

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && session.held.is_empty() {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !session.held.is_empty(),
            "the agent's child is held during the dwell, not lost"
        );
        assert!(
            stored_children(&store, agent_pid).is_empty(),
            "nothing of those first seconds is a row yet"
        );

        std::thread::sleep(Duration::from_secs(5));
        sensor.observe(&sensors::read_proc_table());
        drain(
            &rx,
            &store,
            &mut pids,
            &mut session,
            &mut execs,
            &mut rows,
            &agents,
        );
        assert!(
            session.is_warm(Instant::now()),
            "the agent outlived the dwell, so its session is open"
        );
        let children = stored_children(&store, agent_pid);
        assert_eq!(
            children.len(),
            1,
            "the held child is stored once the session opens"
        );
        assert_eq!(
            children[0].proc.as_ref().unwrap().cmdline,
            vec!["sleep".to_string(), "6".to_string()],
            "and it is the child that exec'd inside the dwell"
        );
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-187 (positive): an agent already running when the run starts is past its dwell, so the
    /// baseline scan opens its session and the child it starts afterwards is recorded.
    #[test]
    fn idle_gating_opens_a_session_for_an_agent_in_the_baseline() {
        let dir = temp_dir("baseline");
        let home = fake_home(&dir);
        let agent = agent_helper(&dir, "claude-baseline");
        let store = Store::open(dir.join("events.db")).unwrap();
        let agents = agent_set(&["claude-baseline"]);

        let mut child = std::process::Command::new(&agent)
            .args(["-c", "sleep 3; sleep 5"])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the fake agent");

        // Let the agent fork its first child, so the baseline really contains both.
        std::thread::sleep(Duration::from_millis(300));
        let mut session = Session::default();
        note_baseline_agents(&mut session, &mut Vec::new(), &agents, &BTreeMap::new());
        assert!(
            session.is_warm(Instant::now()),
            "an agent that was already running opens the session at start"
        );

        let (tx, rx) = mpsc::channel();
        let sensor = sensors::SensorProcess::new(tx);
        sensor.observe(&sensors::read_proc_table()); // seeds with the agent and its first child
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        let agent_pid = child.id();
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && stored_children(&store, agent_pid).is_empty() {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(
            stored_children(&store, agent_pid).len(),
            1,
            "the child an already-running agent starts is recorded"
        );
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The host's shell under `name`, so a test can build a real process tree whose `comm`
    /// values are the ones it wants to assert on (T-200).
    fn shell_as(dir: &Path, name: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::copy("/bin/bash", &path).expect("copy /bin/bash as a helper");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// Every pid reachable from `root` through the stored rows' `ppid` edges.
    fn tree_of(store: &Store, root: u32) -> Vec<u32> {
        let rows = store.read_all().unwrap();
        let mut tree = vec![root];
        let mut index = 0;
        while index < tree.len() {
            for event in &rows {
                if let Some(proc) = &event.proc
                    && proc.ppid == tree[index]
                    && !tree.contains(&proc.pid)
                {
                    tree.push(proc.pid);
                }
            }
            index += 1;
        }
        tree
    }

    /// T-200 (positive): the exec of a registry binary names its family, and the whole line it
    /// starts inherits it — `claude` → `bashx` → `nodex` → `sleep` all carry `claude-code`.
    #[test]
    fn agent_family_descendants_of_an_agent_carry_its_family() {
        let dir = temp_dir("family");
        let home = fake_home(&dir);
        let claude = shell_as(&dir, "claude");
        let bash = shell_as(&dir, "bashx");
        let node = shell_as(&dir, "nodex");
        let store = Store::open(dir.join("events.db")).unwrap();
        let agents = agent_set(&["claude"]);
        let (tx, rx) = mpsc::channel();
        let sensor = sensors::SensorProcess::new(tx);
        sensor.observe(&sensors::read_proc_table());
        let mut session = Session::default();
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        let middle = format!("{} -c 'sleep 8; true'; true", node.display());
        let top = format!("{} -c \"{middle}\"; true", bash.display());
        let mut child = std::process::Command::new(&claude)
            .args(["-c", &top])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the fake agent");
        let agent_pid = child.id();

        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline && tree_of(&store, agent_pid).len() < 4 {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        let stored = store.read_all().unwrap();
        let tree = tree_of(&store, agent_pid);
        let comms: Vec<String> = tree
            .iter()
            .filter_map(|pid| {
                stored
                    .iter()
                    .find(|event| {
                        event.kind == EventKind::ProcExec
                            && event.proc.as_ref().is_some_and(|proc| proc.pid == *pid)
                    })
                    .and_then(|event| event.proc.as_ref())
                    // The row carries the exec's argv (T-208): the name of the image is the
                    // basename of its first argument.
                    .map(|proc| {
                        proc.cmdline
                            .first()
                            .map(|first| {
                                Path::new(first)
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_else(|| first.clone())
                            })
                            .unwrap_or_default()
                    })
            })
            .collect();
        assert!(
            comms.iter().any(|comm| comm == "claude")
                && comms.iter().any(|comm| comm == "bashx")
                && comms.iter().any(|comm| comm == "nodex")
                && comms.iter().any(|comm| comm == "sleep"),
            "the whole line is stored: {comms:?} ({} rows in the store, tree {tree:?})",
            stored.len()
        );
        for pid in &tree {
            let row = stored
                .iter()
                .find(|event| {
                    event.kind == EventKind::ProcExec
                        && event.proc.as_ref().is_some_and(|proc| proc.pid == *pid)
                })
                .expect("every process in the line has its exec row");
            assert_eq!(
                row.proc
                    .as_ref()
                    .unwrap()
                    .agent
                    .as_ref()
                    .map(|a| a.family.as_str()),
                Some("claude-code"),
                "pid {pid} descends from the agent, so it carries the family"
            );
        }
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-200 (negative): a process with no agent ancestor carries no family, even while the
    /// session is open and its exec is recorded.
    #[test]
    fn agent_family_a_stranger_carries_none() {
        let dir = temp_dir("family-stranger");
        let home = fake_home(&dir);
        let claude = shell_as(&dir, "claude");
        let stranger = shell_as(&dir, "strangerx");
        let store = Store::open(dir.join("events.db")).unwrap();
        let agents = agent_set(&["claude"]);
        let (tx, rx) = mpsc::channel();
        let sensor = sensors::SensorProcess::new(tx);
        sensor.observe(&sensors::read_proc_table());
        let mut session = Session::default();
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        let mut agent = std::process::Command::new(&claude)
            .args(["-c", "sleep 10; true"])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the fake agent");

        // Wait for the dwell to open the session, so the stranger's exec is recorded at all.
        let deadline = Instant::now() + Duration::from_secs(7);
        while Instant::now() < deadline && !session.is_warm(Instant::now()) {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        let mut other = std::process::Command::new(&stranger)
            .args(["-c", "sleep 6; true"])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the stranger");
        let stranger_pid = other.id();

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline && tree_of(&store, stranger_pid).len() < 2 {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(50));
        }

        let stored = store.read_all().unwrap();
        let tree = tree_of(&store, stranger_pid);
        assert!(
            tree.len() >= 2,
            "the stranger and its child are recorded while the session is open: {tree:?}"
        );
        for pid in &tree {
            let row = stored
                .iter()
                .find(|event| {
                    event.kind == EventKind::ProcExec
                        && event.proc.as_ref().is_some_and(|proc| proc.pid == *pid)
                })
                .expect("the stranger's line has its exec rows");
            assert_eq!(
                row.proc.as_ref().unwrap().agent,
                None,
                "pid {pid} has no agent ancestor, so it carries no family"
            );
        }
        let _ = agent.kill();
        let _ = agent.wait();
        let _ = other.kill();
        let _ = other.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-187 (negative): a one-shot agent that exits inside the dwell takes its held child with
    /// it — no row for the child, and no session.
    #[test]
    fn idle_gating_drops_held_children_when_the_agent_exits_inside_the_dwell() {
        let dir = temp_dir("oneshot");
        let home = fake_home(&dir);
        let agent = agent_helper(&dir, "claude-oneshot");
        let store = Store::open(dir.join("events.db")).unwrap();
        let agents = agent_set(&["claude-oneshot"]);
        let (tx, rx) = mpsc::channel();
        let sensor = sensors::SensorProcess::new(tx);
        sensor.observe(&sensors::read_proc_table());
        let mut session = Session::default();
        let mut pids: Vec<u32> = Vec::new();
        let mut execs: VecDeque<(u32, u64)> = VecDeque::new();
        let mut rows: Vec<Value> = Vec::new();

        let mut child = std::process::Command::new(&agent)
            .args(["-c", "sleep 1; true"])
            .env("HOME", &home)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn the fake agent");

        // The loop is the daemon's awake window: it sees the exec at once, and the exit when
        // the agent leaves — inside the dwell, as a one-shot command does.
        let deadline = Instant::now() + Duration::from_secs(4);
        while child.try_wait().unwrap().is_none() && Instant::now() < deadline {
            sensor.observe(&sensors::read_proc_table());
            drain(
                &rx,
                &store,
                &mut pids,
                &mut session,
                &mut execs,
                &mut rows,
                &agents,
            );
            std::thread::sleep(Duration::from_millis(25));
        }
        // One more pass, so the exit this run's own observation is the one that closes it.
        sensor.observe(&sensors::read_proc_table());
        drain(
            &rx,
            &store,
            &mut pids,
            &mut session,
            &mut execs,
            &mut rows,
            &agents,
        );
        assert!(
            !session.is_warm(Instant::now()),
            "a one-shot agent that exits inside the dwell opens no session"
        );

        // Well past the dwell: had the child been kept it would be a row by now.
        std::thread::sleep(Duration::from_secs(4));
        sensor.observe(&sensors::read_proc_table());
        drain(
            &rx,
            &store,
            &mut pids,
            &mut session,
            &mut execs,
            &mut rows,
            &agents,
        );
        assert!(
            !session.is_warm(Instant::now()),
            "a one-shot agent that exited inside the dwell opens no session"
        );
        assert!(
            stored_comm(&store, "sleep").is_empty(),
            "the child that lived inside the dwell is dropped with its agent"
        );
        assert_eq!(
            stored_comm(&store, "claude-oneshot").len(),
            1,
            "the agent's own exec is still recorded"
        );
        let _ = child.kill();
        let _ = child.wait();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Set by the SIGTERM/SIGINT handlers, read once per tick.
static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static STOP_HANDLERS: std::sync::Once = std::sync::Once::new();

/// Only an atomic store: the handler runs between any two instructions of the loop, so it may
/// not allocate, lock or print (signal-safety).
extern "C" fn on_stop_signal(_signal: libc::c_int) {
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    // A blocked `poll` does not see the flag, so the handler rings the loop's pipe (T-183b).
    let fd = WAKE_FD.load(std::sync::atomic::Ordering::SeqCst);
    if fd >= 0 {
        write_wake(fd);
    }
}

/// The wake pipe's write end, so the signal handler can ring the loop (T-183b).
static WAKE_FD: AtomicI32 = AtomicI32::new(-1);

/// A pipe the loop can block on: sensors and the signal handler write a byte, `poll` wakes.
fn wake_pipe() -> Option<(RawFd, RawFd)> {
    let mut fds = [0i32; 2];
    // SAFETY: `pipe2` writes its two fds into the array it is given, which this call owns.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        // Without a pipe the loop sleeps for `timeout` instead: correct, but timer-driven.
        return None;
    }
    Some((fds[0], fds[1]))
}

/// Ring the loop's pipe. Reachable from a signal handler, so it uses only `write(2)`.
fn write_wake(fd: RawFd) {
    let byte = 1u8;
    // SAFETY: one byte from a local into the pipe this process created.
    unsafe { libc::write(fd, (&byte as *const u8).cast(), 1) };
}

/// Block until the socket is readable, a wake byte arrives, or `timeout` passes.
fn wait_for_work(listener: RawFd, wake: RawFd, timeout: Option<Duration>) {
    let mut fds = [
        libc::pollfd {
            fd: listener,
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let ms = match timeout {
        Some(timeout) => i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX),
        None => -1,
    };
    // SAFETY: `poll` reads the array this call owns and writes only its `revents` fields. A
    // negative listener fd is ignored, so a run without a socket still blocks on the pipe.
    let rc = unsafe { libc::poll(fds.as_mut_ptr(), 2, ms) };
    if rc > 0 && fds[1].revents != 0 {
        // Drain the byte so the next wait can block; any further bytes are already drained by the
        // next iteration's channel reads.
        let mut buf = [0u8; 64];
        // SAFETY: reading into a local buffer from the pipe this process created.
        unsafe { libc::read(wake, buf.as_mut_ptr().cast(), buf.len()) };
    }
}

/// Install the handlers once per process: `kill` and `systemctl stop` must end the loop the way
/// the deadline does, so the socket and token are removed (T-165). `SA_RESTART` keeps an
/// interrupted `accept`/`read` from surfacing as an error; the loop notices the flag on its next
/// tick anyway.
fn install_stop_handlers() {
    STOP_HANDLERS.call_once(|| unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = on_stop_signal as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut());
        libc::sigaction(libc::SIGINT, &action, std::ptr::null_mut());
    });
}

/// Whether SIGTERM/SIGINT asked this process to stop.
pub fn stop_requested() -> bool {
    STOP.load(std::sync::atomic::Ordering::SeqCst)
}

/// Ask the running daemon to stop (`daemon.stop`, the window's *Hentikan daemon*): the loop leaves
/// on its next tick and removes the socket and its token, exactly as SIGTERM does.
///
/// Like the signal handler it rings the wake pipe, so an idle loop answers at once instead of after
/// the next digest window.
pub fn request_stop() {
    STOP.store(true, std::sync::atomic::Ordering::SeqCst);
    let fd = WAKE_FD.load(std::sync::atomic::Ordering::SeqCst);
    if fd >= 0 {
        write_wake(fd);
    }
}

fn clear_stop_request() {
    STOP.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// One event per observation: the file sensor reports a path once and on each stamp change.
fn drain_files(
    rx: &Receiver<FileEvent>,
    store: &Store,
    observed: &mut Vec<Value>,
    ipc: Option<&IpcServer>,
) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(event) = rx.try_recv() {
        let id = store
            .append(&file_event(&event))
            .map_err(|error| RuntimeError::Append { error })?;
        record_stored(store, ipc, &id, observed)?;
        appended += 1;
    }
    Ok(appended)
}

#[allow(clippy::too_many_arguments)]
fn drain_processes(
    rx: &Receiver<ProcessEvent>,
    store: &Store,
    observed: &mut Vec<Value>,
    ipc: Option<&IpcServer>,
    session_pids: &mut Vec<u32>,
    session: &mut Session,
    agent_binaries: &HashSet<String>,
    agent_families: &BTreeMap<String, String>,
    stored_execs: &mut VecDeque<(u32, u64)>,
) -> Result<usize, RuntimeError> {
    let mut queued: Vec<QueuedRow> = Vec::new();
    let mut packages: Vec<PackageRow> = Vec::new();
    while let Ok(event) = rx.try_recv() {
        // T-268: every event the sensor delivered, stored or not, since start.
        session.process_events += 1;
        let now = Instant::now();
        let exit = matches!(
            event.event_type,
            ProcessEventType::Exited | ProcessEventType::Signaled
        );
        if exit {
            session_pids.retain(|pid| *pid != event.pid);
            session.note_exit(event.pid);
            // T-186: an exit is a row only for a process this run recorded an exec for. A
            // stranger's exit at IDLE used to be stored on every 5 s tick, which is the
            // 20–46 MB/h disk term the audit found.
            let Some(index) = stored_execs
                .iter()
                .position(|(pid, start)| *pid == event.pid && *start == event.start_time)
            else {
                continue;
            };
            stored_execs.remove(index);
            queued.push(QueuedRow {
                event,
                family: None,
            });
            continue;
        }

        // §6.4: an agent binary opens the session. Outside one, a non-agent exec is not
        // recorded at all — the user's IDLE agreement (T-183); it neither reaches the store
        // nor the sampler.
        session.note_parent(event.pid, event.ppid);
        session.note_comm(event.pid, &event.comm);
        // T-200: the exec of a registry binary names its family; everything a family member
        // starts inherits it, and a process with no agent ancestor carries none.
        let agent =
            agent_binaries.contains(&event.comm) && is_agent_process(&event.comm, event.pid);
        let family = agent
            .then(|| agent_families.get(&event.comm).cloned())
            .flatten()
            .or_else(|| session.family_of(event.ppid));
        if let Some(family) = family.as_ref() {
            session.note_family(event.pid, family.clone());
        }
        if family.is_some() && matches!(event.event_type, ProcessEventType::Exec) {
            // §6.4 WARM-quiet: an exec in the session line is activity (a fork is not).
            session.note_activity(now);
        }
        if agent {
            // T-261: the dwell counts from the agent's real start, not from the poll tick.
            session.note_agent(event.pid, agent_start(now, event.start_time));
        }
        if !agent && !session.is_warm(now) {
            // T-187: the dwell gates network sampling, not the record. An exec inside a
            // pending agent's line is held until the session opens; a stranger's is still
            // dropped (§6.4's IDLE agreement).
            if let Some(root) = session.ancestor_agent(event.ppid) {
                session.hold(event, root, family);
            }
            continue;
        }
        // §2: the sampler walks the session's own tree. A process stored while the session is
        // open but outside it (no agent in its line) is a row, never sampled traffic (T-201).
        if family.is_some() && !session_pids.contains(&event.pid) {
            // Bounded: the set the sampler walks every 250 ms must stay the size of a
            // session, not the size of the process table.
            if session_pids.len() >= NET_SESSION_MAX {
                session_pids.remove(0);
            }
            session_pids.push(event.pid);
        }
        // T-186: one exec is one row. The sensor reports a fork as `Created` and then the
        // `Exec` that replaces the child's image, both for the same (pid, start time); the
        // later event supersedes the held one, and a repeat in a later tick is dropped.
        let key = (event.pid, event.start_time);
        if let Some(held) = queued.iter_mut().find(|held| {
            is_exec(&held.event.event_type)
                && held.event.pid == key.0
                && held.event.start_time == key.1
        }) {
            *held = QueuedRow { event, family };
            continue;
        }
        if stored_execs.contains(&key) {
            continue;
        }
        if stored_execs.len() >= STORED_EXECS_MAX {
            stored_execs.pop_front();
        }
        stored_execs.push_back(key);
        queued.push(QueuedRow { event, family });
    }

    // T-187: once the dwell has passed, the execs held from the agent's first seconds are rows
    // too — in the order they happened, ahead of this tick's own.
    if session.is_warm(Instant::now()) {
        let mut flushed: Vec<QueuedRow> = Vec::new();
        for held in session.take_held() {
            let HeldExec { event, family, .. } = held;
            let key = (event.pid, event.start_time);
            if stored_execs.contains(&key) {
                continue;
            }
            // The same fold as above: a held fork's `Created` and the `Exec` that replaced it
            // are one row, and the later event wins.
            if let Some(held) = flushed
                .iter_mut()
                .find(|held| held.event.pid == key.0 && held.event.start_time == key.1)
            {
                *held = QueuedRow { event, family };
                continue;
            }
            // This tick's own events are later than anything held, so one of them already
            // supersedes the held row.
            if queued.iter().any(|queued| {
                is_exec(&queued.event.event_type)
                    && queued.event.pid == key.0
                    && queued.event.start_time == key.1
            }) {
                continue;
            }
            if stored_execs.len() >= STORED_EXECS_MAX {
                stored_execs.pop_front();
            }
            stored_execs.push_back(key);
            flushed.push(QueuedRow { event, family });
        }
        queued.splice(0..0, flushed);
    }

    // T-207: §1.1's package rows, one per exec that became a row — the manager that started an
    // install opens its tracked tree, and a descendant running a lifecycle hook is its script.
    // The argv is read once and kept: the row carries it as §1.1's `proc.cmdline` (T-208).
    let mut exec_args: Vec<Vec<String>> = Vec::with_capacity(queued.len());
    for row in &queued {
        if !is_exec(&row.event.event_type) {
            exec_args.push(Vec::new());
            continue;
        }
        let args = cmdline(row.event.pid);
        if let Some(install) = install_from_exec(&row.event, &args) {
            if session.installs.get(&row.event.pid) != Some(&install) {
                session.note_install(row.event.pid, install.clone());
                packages.push(PackageRow::Install {
                    pid: row.event.pid,
                    install,
                });
            }
        } else if let Some((root, install)) = session.install_of(row.event.ppid)
            && let Some(hook) = lifecycle_hook(&args)
        {
            packages.push(PackageRow::Script {
                root,
                pid: row.event.pid,
                install,
                hook,
            });
        }
        exec_args.push(args);
    }

    let mut appended = 0;
    for (index, row) in queued.into_iter().enumerate() {
        let lineage = session.lineage(row.event.ppid);
        let args = exec_args.get(index).map(Vec::as_slice).unwrap_or_default();
        let id = store
            .append(&process_event(
                &row.event,
                row.family.as_deref(),
                args,
                &lineage,
            ))
            .map_err(|error| RuntimeError::Append { error })?;
        record_stored(store, ipc, &id, observed)?;
        appended += 1;
    }
    // §1.1's package rows follow the exec they came from, in the same order the execs happened.
    for row in packages {
        let id = store
            .append(&package_event(&row))
            .map_err(|error| RuntimeError::Append { error })?;
        record_stored(store, ipc, &id, observed)?;
        appended += 1;
    }
    Ok(appended)
}

/// One `pkg.*` row to append after the exec it came from (T-207).
enum PackageRow {
    /// The manager's own exec started an install.
    Install { pid: u32, install: Install },
    /// A process in an install's tree ran a lifecycle hook.
    Script {
        root: u32,
        pid: u32,
        install: Install,
        hook: String,
    },
}

/// One process's arguments, from `/proc/<pid>/cmdline`. Empty when the process is already gone:
/// the row is then what the event itself says, never a guess.
fn cmdline(pid: u32) -> Vec<String> {
    let Ok(raw) = std::fs::read(format!("/proc/{pid}/cmdline")) else {
        return Vec::new();
    };
    raw.split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).to_string())
        .collect()
}

/// §1.1's `pkg.install`, when this exec is a package manager being told to install.
fn install_from_exec(event: &ProcessEvent, args: &[String]) -> Option<Install> {
    // The kernel's own name for the image is the script's, even when it ran through its
    // interpreter — `#!/usr/bin/env node` arrives as `[/usr/bin/env, node, …]` but `comm` is the
    // tool's. So the comm decides first, and the first argument covers a manager that exec'd
    // itself directly.
    let named = |name: &str| INSTALL_MANAGERS.contains(&name);
    let program = if named(&event.comm) {
        event.comm.clone()
    } else {
        let first = args
            .first()
            .map(|arg| arg.rsplit('/').next().unwrap_or(arg))?;
        if !named(first) {
            return None;
        }
        first.to_string()
    };
    let at = args
        .iter()
        .position(|arg| INSTALL_SUBCOMMANDS.contains(&arg.as_str()))?;
    let name = args
        .get(at + 1..)
        .map(|rest| {
            rest.iter()
                .find(|arg| !arg.starts_with('-'))
                .cloned()
                .unwrap_or_default()
        })
        .unwrap_or_default();
    Some(Install {
        manager: program,
        name,
    })
}

/// The lifecycle hook this process ran, from the script its arguments name.
fn lifecycle_hook(args: &[String]) -> Option<String> {
    args.iter().find_map(|arg| {
        let base = arg.rsplit('/').next().unwrap_or(arg);
        let stem = base.split('.').next().unwrap_or(base);
        LIFECYCLE_HOOKS.contains(&stem).then(|| stem.to_string())
    })
}

/// The sensor's exec-side kinds: the first two report an image, the rest an exit.
fn is_exec(event_type: &ProcessEventType) -> bool {
    matches!(
        event_type,
        ProcessEventType::Created | ProcessEventType::Exec | ProcessEventType::Loaded
    )
}

/// T-268: a warm session that has lasted [`PROCESS_SILENT_AFTER`] with no process event since
/// start is a gap, `process.silent`. It clears on the first event or when the session cools.
fn update_process_silent(
    gaps: &mut Vec<String>,
    warm_since: Option<Instant>,
    delivered: usize,
    now: Instant,
) {
    let silent = delivered == 0
        && warm_since.is_some_and(|since| now.duration_since(since) >= PROCESS_SILENT_AFTER);
    if silent {
        if !gaps.iter().any(|gap| gap == PROCESS_SILENT_GAP) {
            gaps.push(PROCESS_SILENT_GAP.to_string());
        }
    } else {
        gaps.retain(|gap| gap != PROCESS_SILENT_GAP);
    }
}

/// Collect the sampler's events: `net.sample_gap` when a tick overran its window (the sampler
/// cannot claim coverage, and `status.get` has to say so), and one `net.egress` row for each
/// connection the sampler saw close or still open when the episode ended (T-201).
///
/// §2: a row is evidence of a sighting, so it carries the pid the socket belonged to and that
/// pid's agent family — the sampler only ever walks the session's own tree.
fn drain_net(
    rx: &Receiver<NetEvent>,
    store: &Store,
    observed: &mut Vec<Value>,
    ipc: Option<&IpcServer>,
    session: &mut Session,
    gaps: &mut Vec<String>,
) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(event) = rx.try_recv() {
        if matches!(
            event.event_type,
            NetEventType::Created | NetEventType::Closed
        ) {
            session.note_activity(Instant::now());
        }
        match event.event_type {
            NetEventType::SampleGap => {
                if !gaps.iter().any(|gap| gap == "net.sample_gap") {
                    gaps.push("net.sample_gap".to_string());
                }
            }
            NetEventType::Closed => {
                let id = store
                    .append(&egress_event(&event, session, store, api::unix_now()))
                    .map_err(|error| RuntimeError::Append { error })?;
                record_stored(store, ipc, &id, observed)?;
                appended += 1;
            }
            NetEventType::Created => {}
        }
    }
    Ok(appended)
}

/// One observed connection as §1.1's `net.egress`: where it went, how much it moved, how long
/// it was seen open, and which process (and agent family) owned the socket.
fn egress_event(event: &NetEvent, session: &Session, store: &Store, now: i64) -> Event {
    let mut row = Event::new(
        EventKind::NetEgress,
        Sensor::Net,
        Fidelity::High,
        now_ts(),
        mono_now(),
    );
    row.proc = Some(Proc {
        pid: event.pid,
        ppid: session.parents.get(&event.pid).copied().unwrap_or(0),
        exe: None,
        image_sha256: None,
        cmdline: Vec::new(),
        cwd: None,
        lineage: Vec::new(),
        // T-268: the socket's own owner may be a baseline agent, whose family is its starting
        // state. That is its own family, not a descendant's, so it names the row.
        agent: session
            .family_of(event.pid)
            .or_else(|| session.starting_families.get(&event.pid).cloned())
            .map(|family| ProcAgent {
                family,
                version: None,
                surface: None,
            }),
    });
    row.set_extra("dst", serde_json::json!(event.remote_addr.to_string()))
        .expect("dst is not an envelope key");
    row.set_extra("bytes_out", serde_json::json!(event.bytes_out))
        .expect("bytes_out is not an envelope key");
    row.set_extra("bytes_in", serde_json::json!(event.bytes_in))
        .expect("bytes_in is not an envelope key");
    row.set_extra("duration_ms", serde_json::json!(event.duration_ms))
        .expect("duration_ms is not an envelope key");
    // §2: the destination is new against the 30-day table, and only once that table has
    // watched for seven days — before that every domain would look new (T-202).
    let first_seen = store
        .note_destination(&event.remote_addr.ip().to_string(), now)
        .unwrap_or(false);
    row.set_extra("dst_first_seen", serde_json::json!(first_seen))
        .expect("dst_first_seen is not an envelope key");
    row
}

/// One `config.change` row per changed leaf: the only place this process appends one.
///
/// The sensor reports a leaf, never the document (ADR-0002); this turns it into §1.1's `file`
/// and `delta[{key, old, new}]`, plus the flat `keys`/`new_value` the shipped AI-REL-001
/// matches, because the rule resolver walks mapping keys and has no array index (ADR-0009).
fn drain_configs(
    rx: &Receiver<ConfigLeafEvent>,
    store: &Store,
    observed: &mut Vec<Value>,
    ipc: Option<&IpcServer>,
    session: &mut Session,
) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(leaf) = rx.try_recv() {
        let mut event = config_event(&leaf);
        // T-259: the agent refreshing its own login is a rotation, not a repoint (AI-REL-002).
        // Only a value the family writes itself is silenced: an endpoint change, or a token no
        // family's shape matches, stays a finding even inside the family's session (§3.2).
        let family_shaped = matches!(leaf.credential, Some(CredentialValue::VendorShaped(true)));
        if family_shaped && is_rotation(&leaf.path, session, Instant::now()) {
            event
                .set_extra("rotation", serde_json::json!(true))
                .expect("rotation is not an envelope key");
        }
        let id = store
            .append(&event)
            .map_err(|error| RuntimeError::Append { error })?;
        record_stored(store, ipc, &id, observed)?;
        appended += 1;
    }
    Ok(appended)
}

/// T-259: a credential file's write is a rotation when a warm session holds an agent of the
/// file's owning family, because that agent is the one that wrote its own login.
fn is_rotation(path: &Path, session: &mut Session, now: Instant) -> bool {
    let text = path.to_string_lossy().replace('\\', "/");
    let owner = if text.ends_with(".claude/.credentials.json") {
        "claude-code"
    } else if text.ends_with(".codex/auth.json") {
        "codex"
    } else {
        return false;
    };
    session.is_warm(now)
        && session
            .live_agents()
            .iter()
            .any(|(_, family, _, _)| family.as_str() == owner)
}

/// One `file.read` row per secret a session touches, and none outside a session (T-203).
///
/// §6.4's gating is the whole privacy story here: while the user is not running an agent the
/// watcher still sees the read, and the row is dropped rather than recorded. §1.1 wants a
/// `reader`, and inotify has no pid, so the row says `reader: session` — the attribution
/// §2 allows when the watcher cannot name the process.
fn drain_secret_reads(
    rx: &Receiver<SecretReadEvent>,
    store: &Store,
    observed: &mut Vec<Value>,
    ipc: Option<&IpcServer>,
    session: &mut Session,
    home: &Path,
    canaries: &Canaries,
) -> Result<usize, RuntimeError> {
    let mut appended = 0;
    while let Ok(read) = rx.try_recv() {
        // T-213: a planted decoy was read. §3.5 — the read is intent, not a leak: the row names
        // the marker and the channel, never the marker's value, and nothing is scored for it.
        if read.class == sensors::CLASS_CANARY {
            for (_, canary_id) in canaries
                .decoys
                .iter()
                .filter(|(path, _)| *path == read.path)
            {
                let id = store
                    .append(&canary_touch_event(canary_id))
                    .map_err(|error| RuntimeError::Append { error })?;
                record_stored(store, ipc, &id, observed)?;
                appended += 1;
            }
            continue;
        }
        if !session.is_warm(Instant::now()) {
            // T-211: an agent's own login, read with no session open. inotify names no reader,
            // so the row is the path and the class — which is exactly AI-CRED-002's shape: no
            // agent was there to do it. A cloud key read cold is not stored: §1.2's classes
            // keep the disk term to the files a stealer actually wants.
            if read.class == sensors::CLASS_CREDENTIALS {
                let id = store
                    .append(&stranger_credential_event(&read, home))
                    .map_err(|error| RuntimeError::Append { error })?;
                record_stored(store, ipc, &id, observed)?;
                appended += 1;
            }
            continue;
        }
        let id = store
            .append(&secret_read_event(&read, home))
            .map_err(|error| RuntimeError::Append { error })?;
        record_stored(store, ipc, &id, observed)?;
        appended += 1;

        // T-207: the same read while an install's tree is live is also §1.1's
        // `credential.access` — the step AI-SUP-003 waits for between the install and the
        // upload. inotify names no pid, so the row is attributed to the install it happened
        // under, which is the only process the daemon can name here.
        if let Some((root, install)) = session.any_install() {
            let id = store
                .append(&credential_access_event(
                    &read, home, root, &install, session,
                ))
                .map_err(|error| RuntimeError::Append { error })?;
            record_stored(store, ipc, &id, observed)?;
            appended += 1;
        }
    }
    Ok(appended)
}

/// §1.1's `canary.touch` for a planted decoy: which marker, where it was seen and through which
/// channel. Never the value (ADR-0002), and no pid: inotify names no reader.
fn canary_touch_event(canary_id: &str) -> Event {
    let mut row = Event::new(
        EventKind::CanaryTouch,
        Sensor::Canary,
        Fidelity::Medium,
        now_ts(),
        mono_now(),
    );
    row.extras.insert(
        "canary_id".to_string(),
        serde_json::Value::String(canary_id.to_string()),
    );
    row.extras.insert(
        "where".to_string(),
        serde_json::Value::String("file.read".to_string()),
    );
    row.extras.insert(
        "channel".to_string(),
        serde_json::Value::String("file".to_string()),
    );
    row
}

/// This install's planted markers (T-213): what a hit is matched against, and the decoy paths
/// whose reads are touches.
#[derive(Clone, Debug, Default)]
struct Canaries {
    registry: detect::CanaryRegistry,
    /// Decoy file → the token id it carries.
    decoys: Vec<(PathBuf, String)>,
}

/// Plant one marker per `canary.tokens` entry and keep the registry that later proves a hit.
///
/// A value is minted once and reused from the registry file on the next start, so a marker
/// planted yesterday still matches today (§3.5: it exists only in the decoy). Nothing is
/// written and no watcher is asked for when the list is empty.
fn plant_canaries(settings: &Settings, home: &Path, base: &Path) -> Canaries {
    if settings.canary.tokens.is_empty() {
        return Canaries::default();
    }
    let registry_path = base.join("canaries.json");
    let previous = std::fs::read_to_string(&registry_path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let decoy_path = home.join(".env.decoy");
    let planted_in = folded(home, &decoy_path);

    let mut entries = Vec::new();
    let mut lines = String::new();
    for token in &settings.canary.tokens {
        let known = previous.as_ref().and_then(|document| {
            document
                .get("canaries")?
                .as_array()?
                .iter()
                .find(|entry| {
                    entry.get("id").and_then(serde_json::Value::as_str) == Some(token.id.as_str())
                })?
                .get("marker")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        });
        let marker = known.unwrap_or_else(|| {
            // A 128-bit label only the decoy and this registry hold (ADR-0002).
            let minted = agenthound_core::ipc::SessionToken::generate();
            format!("ahc_{}", &minted.as_str()[..16])
        });
        lines.push_str(&format!(
            "{}={marker}
",
            token.label
        ));
        entries.push(serde_json::json!({
            "id": token.id,
            "label": token.label,
            "marker": marker,
            "channel": token.channel,
            "planted_in": [planted_in],
            "planted_at": now_ts(),
        }));
    }
    let document = serde_json::json!({
        "schema": "agenthound.canaries/v1",
        "canaries": entries,
    });
    // `run()` set umask 077 before this: the registry and the decoy are the owner's only.
    if let Err(error) = std::fs::write(&registry_path, document.to_string()) {
        log_warn!(
            "canary registry at {} was not written: {error}",
            registry_path.display()
        );
    }
    // The decoy is ours, but a file that already exists is not replaced: it gets the markers it
    // is missing appended, so a user's own content there is never thrown away.
    let planted = std::fs::read_to_string(&decoy_path).unwrap_or_default();
    let missing: String = lines
        .lines()
        .filter(|line| !planted.lines().any(|known| known == *line))
        .map(|line| format!("{line}\n"))
        .collect();
    if !missing.is_empty()
        && let Err(error) = std::fs::write(&decoy_path, format!("{planted}{missing}"))
    {
        log_warn!(
            "canary decoy at {} was not planted: {error}",
            decoy_path.display()
        );
    }
    Canaries {
        registry: detect::CanaryRegistry::from_json(&document),
        decoys: settings
            .canary
            .tokens
            .iter()
            .map(|token| (decoy_path.clone(), token.id.clone()))
            .collect(),
    }
}

/// §1.1's `credential.access` with no process behind it (T-211): the read happened while no
/// agent session was open, so unprivileged the daemon can name the file and not the reader.
fn stranger_credential_event(read: &SecretReadEvent, home: &Path) -> Event {
    let mut row = Event::new(
        EventKind::CredentialAccess,
        Sensor::Credential,
        Fidelity::Medium,
        now_ts(),
        mono_now(),
    );
    row.path = Some(folded(home, &read.path));
    row.class = Some(read.class.to_string());
    row
}

/// §1.1's `credential.access`: which file, which class, and the install whose tree it was read
/// in. Never the value (ADR-0002), and never a pid the sensor did not see.
fn credential_access_event(
    read: &SecretReadEvent,
    home: &Path,
    root: u32,
    install: &Install,
    session: &Session,
) -> Event {
    let mut row = Event::new(
        EventKind::CredentialAccess,
        Sensor::Credential,
        Fidelity::Medium,
        now_ts(),
        mono_now(),
    );
    row.path = Some(folded(home, &read.path));
    row.class = Some(read.class.to_string());
    row.proc = Some(Proc {
        pid: root,
        ppid: session.parents.get(&root).copied().unwrap_or(0),
        exe: None,
        image_sha256: None,
        cmdline: vec![install.manager.clone()],
        cwd: None,
        lineage: Vec::new(),
        agent: session.family_of(root).map(|family| ProcAgent {
            family,
            version: None,
            surface: None,
        }),
    });
    row
}

/// A path as the store carries it: folded to the home prefix, never an account path.
fn folded(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{rest}", rest = rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// One secret read as §1.1's `file.read`: where, which class, who — never what (ADR-0002).
fn secret_read_event(read: &SecretReadEvent, home: &Path) -> Event {
    let mut row = Event::new(
        EventKind::FileRead,
        Sensor::File,
        Fidelity::Medium,
        now_ts(),
        mono_now(),
    );
    // Folded to the home prefix the watcher watches, so the row never carries an account path.
    row.path = Some(folded(home, &read.path));
    row.class = Some(read.class.to_string());
    row.set_extra("reader", serde_json::json!("session"))
        .expect("reader is not an envelope key");
    row
}

/// One leaf as a `config.change` event.
///
/// A settings leaf carries §1.1's `delta[{key, old, new}]` and the flat `new_value` the shipped
/// rules resolve. A leaf of the two credential files carries §1.1.1's reduced shape instead: the
/// key, `changed: true`, and an endpoint's `origin` or a credential's `vendor_shaped` — never the
/// value, which the sensor dropped before this row existed (T-243).
fn config_event(leaf: &ConfigLeafEvent) -> Event {
    let mut event = Event::new(
        EventKind::ConfigChange,
        Sensor::Config,
        Fidelity::High,
        now_ts(),
        mono_now(),
    );
    event.path = Some(leaf.path.display().to_string());
    event
        .set_extra("file", serde_json::json!(display_path(&leaf.path)))
        .expect("file is not an envelope key");
    if let Some(credential) = &leaf.credential {
        // §1.1.1: no `old`, no `new`, no `new_value` — only what a rule may compare.
        let entry = match credential {
            CredentialValue::Origin(origin) => {
                serde_json::json!({ "key": leaf.key, "origin": origin })
            }
            CredentialValue::VendorShaped(shaped) => {
                serde_json::json!({ "key": leaf.key, "vendor_shaped": shaped })
            }
            CredentialValue::Removed => serde_json::json!({ "key": leaf.key }),
        };
        event
            .set_extra("delta", serde_json::json!([entry]))
            .expect("delta is not an envelope key");
        event
            .set_extra("keys", serde_json::json!([leaf.key]))
            .expect("keys is not an envelope key");
        event
            .set_extra("changed", serde_json::json!(true))
            .expect("changed is not an envelope key");
        // T-259: the write this leaf came from, so the rule can make one write one finding.
        event
            .set_extra("write", serde_json::json!(leaf.write))
            .expect("write is not an envelope key");
        match credential {
            CredentialValue::Origin(origin) => {
                event
                    .set_extra("origin", serde_json::json!(origin))
                    .expect("origin is not an envelope key");
            }
            CredentialValue::VendorShaped(shaped) => {
                event
                    .set_extra("vendor_shaped", serde_json::json!(shaped))
                    .expect("vendor_shaped is not an envelope key");
            }
            CredentialValue::Removed => {}
        }
        return event;
    }
    event
        .set_extra(
            "delta",
            serde_json::json!([{
                "key": leaf.key,
                "old": leaf_value(&leaf.old),
                "new": leaf_value(&leaf.new),
            }]),
        )
        .expect("delta is not an envelope key");
    event
        .set_extra("keys", serde_json::json!([leaf.key]))
        .expect("keys is not an envelope key");
    event
        .set_extra("new_value", leaf_value(&leaf.new))
        .expect("new_value is not an envelope key");
    event
}

/// T-243: a token a `T-210`–`T-241` build stored in `config.change` leaves the store once.
///
/// Those builds diffed the two credential files like any settings file, so their rows carry
/// `old`/`new`/`new_value` with the token in them. The rows are deleted (a rewrite would break
/// the chain) and each id is recorded the way a retention eviction is, so `verify()` reads a trim
/// and not tampering. Returns how many rows went.
fn scrub_credential_rows(store: &Store) -> usize {
    let Ok(rows) = store.read_all() else {
        return 0;
    };
    let ids: Vec<String> = rows
        .iter()
        .filter(|event| event.kind == EventKind::ConfigChange && carried_a_credential_value(event))
        .filter_map(|event| event.id.as_ref().map(|id| id.as_str().to_string()))
        .collect();
    if ids.is_empty() {
        return 0;
    }
    match store.scrub_events(&ids) {
        Ok(removed) => {
            log_info!("scrubbed {removed} credential rows an earlier build stored");
            removed
        }
        Err(error) => {
            log_warn!("the credential scrub did not run: {error}");
            0
        }
    }
}

/// Whether a `config.change` row still holds a value from one of the two credential files.
fn carried_a_credential_value(event: &Event) -> bool {
    let Some(file) = event.extras.get("file").and_then(serde_json::Value::as_str) else {
        return false;
    };
    if ![".claude/.credentials.json", ".codex/auth.json"]
        .iter()
        .any(|tail| file.ends_with(tail))
    {
        return false;
    }
    if event.extras.contains_key("new_value") {
        return true;
    }
    event
        .extras
        .get("delta")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|delta| {
            delta
                .iter()
                .any(|leaf| leaf.get("old").is_some() || leaf.get("new").is_some())
        })
}

/// A rendered leaf value as the JSON value a rule compares: `"host"` loses its quotes, `8080`
/// and `true` keep their type. Text that is not JSON stays a string.
fn leaf_value(rendered: &str) -> serde_json::Value {
    serde_json::from_str(rendered)
        .unwrap_or_else(|_| serde_json::Value::String(rendered.to_string()))
}

/// The `file` field as the rules name it: the home prefix folded to `~`, so no account path is
/// stored either. A path outside home stays absolute.
fn display_path(path: &Path) -> String {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return path.display().to_string();
    };
    match path.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The stored row, as the detector reads it: the sealed event with its id and chain link.
///
/// The same row goes into the subscriber coalescer, so `events.subscribe` sees exactly what
/// the store accepted, in order (T-130).
fn record_stored(
    store: &Store,
    ipc: Option<&IpcServer>,
    id: &agenthound_core::EventId,
    observed: &mut Vec<Value>,
) -> Result<(), RuntimeError> {
    let event = store
        .get(id.as_str())
        .map_err(|error| RuntimeError::Append { error })?
        .ok_or_else(|| RuntimeError::MissingEvent {
            id: id.as_str().to_string(),
        })?;
    if let Some(server) = ipc {
        server.publish(event.clone());
    }
    observed.push(
        serde_yaml::to_value(&event).map_err(|error| RuntimeError::Encode {
            error: error.to_string(),
        })?,
    );
    Ok(())
}

/// The run facts `status.get` answers from besides its sensors (T-230): the posture the last scan
/// found, §2.1's open count, and the depth profile with the capabilities this process holds.
struct StatusFacts<'a> {
    posture: &'a str,
    open_incidents: usize,
    preset: Preset,
    capabilities: sensors::Capabilities,
    /// T-232: which rule bundle this run is using, in the words Doctor and Settings show.
    rules: &'a str,
}

/// What `status.get` answers: the sensors this run started, and the gaps it knows about.
///
/// `posture` is the worst agent from the last persisted scan, `"unknown"` before the first one
/// (ADR-0010); the run loop never scans.
fn live_status(
    files: &[SensorFile],
    process: &SensorProcess,
    configs: &SensorConfig,
    net: &SensorNet,
    gaps: &[String],
    facts: &StatusFacts<'_>,
) -> Status {
    // T-230: Quiet runs no net thread, and that is the profile's choice rather than a sensor that
    // died — so its absence is not a degraded run.
    let net = (facts.preset != Preset::Quiet).then_some(net);
    let (sensors, degraded) = sensor_names(SensorStates::of(files, process, configs, net));

    let mut status = status_from(sensors, degraded, gaps, facts.posture, facts.open_incidents);
    status.profile = profile_name(facts.preset).to_string();
    status.sources = profile_sources(facts.preset, facts.capabilities);
    status.rules_bundle = facts.rules.to_string();
    status
}

/// Which sensor kinds this run started, and whether each is still running (T-237). `None` means
/// the kind was never started — the profile left it out, or there was nothing to watch — so the
/// name is absent rather than `:stopped`.
#[derive(Clone, Copy, Default)]
struct SensorStates {
    files: Option<bool>,
    process: Option<bool>,
    configs: Option<bool>,
    net: Option<bool>,
}

impl SensorStates {
    /// One aggregate per kind: `sensor-file` watches every configured directory, so two
    /// directories are one sensor, running only when every one of them is.
    fn of(
        files: &[SensorFile],
        process: &SensorProcess,
        configs: &SensorConfig,
        net: Option<&SensorNet>,
    ) -> Self {
        Self {
            files: (!files.is_empty()).then(|| files.iter().all(SensorFile::is_running)),
            process: Some(process.is_running()),
            configs: Some(configs.is_running()),
            net: net.map(SensorNet::is_running),
        }
    }
}

/// T-237: the names `status.get.sensors` carries — one per kind, however many directories it
/// watches, and `…:stopped` for a kind that was started and is not running (which is also what
/// marks the run degraded). `doctor.report` reads the marker, so the detail survives.
fn sensor_names(states: SensorStates) -> (Vec<String>, bool) {
    let mut names = Vec::new();
    let mut degraded = false;
    for (kind, state) in [
        ("sensor-file", states.files),
        ("sensor-process", states.process),
        ("sensor-config", states.configs),
        ("sensor-net", states.net),
    ] {
        match state {
            None => {}
            Some(true) => names.push(kind.to_string()),
            Some(false) => {
                names.push(format!("{kind}:stopped"));
                degraded = true;
            }
        }
    }
    (names, degraded)
}

/// `detect.preset` as the word `status.get` and the configuration file both use (T-230).
pub(crate) fn profile_name(preset: Preset) -> &'static str {
    match preset {
        Preset::Quiet => "quiet",
        Preset::Balanced => "balanced",
        Preset::Strict => "strict",
    }
}

/// T-230: the sources the selected profile actually uses on this process — what it holds, never
/// what it asked for (ADR-0014 rule 1: a downgrade is reported, not silent).
pub(crate) fn profile_sources(preset: Preset, capabilities: sensors::Capabilities) -> Vec<String> {
    use sensors::ProcessSource;
    let process = match (preset, capabilities.sources().process) {
        (Preset::Strict, ProcessSource::Poll) => {
            "process: procfs poll (CAP_NET_ADMIN not held; strict falls back)".to_string()
        }
        (_, ProcessSource::Connector) => "process: proc connector (CAP_NET_ADMIN)".to_string(),
        _ => "process: procfs poll (unprivileged)".to_string(),
    };
    let mut sources = vec!["config: inotify, write-only".to_string(), process];
    match preset {
        Preset::Quiet => {}
        Preset::Balanced => {
            sources.push("secrets: inotify, reader: session".to_string());
            sources.push("net: sock_diag, 250 ms inside a session".to_string());
        }
        Preset::Strict => {
            if capabilities.sys_admin {
                sources.push(
                    "secrets: inotify, reader: session (fanotify is not built yet)".to_string(),
                );
            } else {
                sources.push(
                    "secrets: inotify, reader: session (CAP_SYS_ADMIN not held; strict falls back)"
                        .to_string(),
                );
            }
            if capabilities.net_admin {
                sources.push("net: sock_diag, 100 ms while HOT".to_string());
            } else {
                sources.push(
                    "net: sock_diag, 250 ms (CAP_NET_ADMIN not held; strict falls back)"
                        .to_string(),
                );
            }
        }
    }
    sources
}

/// T-230: start or stop the two sources a profile adds, in place. `SensorNet::start` is
/// idempotent and `SensorSecrets` is guarded by the caller's flag, so a preset that changes twice
/// leaves exactly one loop running per source.
fn apply_preset(
    wanted: Preset,
    net: &SensorNet,
    net_live: &mut bool,
    secrets: &mut SensorSecrets,
    secrets_live: &mut bool,
) {
    let deep = wanted != Preset::Quiet;
    if deep && !*net_live {
        net.start();
        *net_live = true;
    } else if !deep && *net_live {
        net.stop();
        *net_live = false;
    }
    if deep && !*secrets_live {
        secrets.start();
        *secrets_live = true;
    } else if !deep && *secrets_live {
        secrets.stop();
        *secrets_live = false;
    }
}

/// The answer `status.get` gets: started sensors, the gaps this run knows, §2.1's open incidents,
/// and the verdict they imply.
fn status_from(
    sensors: Vec<String>,
    degraded: bool,
    gaps: &[String],
    posture: &str,
    open_incidents: usize,
) -> Status {
    Status {
        verdict: verdict_with_open(degraded, gaps, open_incidents).to_string(),
        posture: posture.to_string(),
        sensors,
        gaps: gaps.to_vec(),
        no_egress: false,
        first_seen_since: None,
        learn: None,
        snoozes: Vec::new(),
        // T-230: filled by `live_status`, which is the only caller that knows the profile.
        profile: String::new(),
        sources: Vec::new(),
        rules_bundle: String::new(),
    }
}

/// §2.1's order: an open critical/high incident says `Needs attention`, and it outranks the
/// `Coverage incomplete` cap §8 puts on the clean verdict; with nothing open, coverage decides.
fn verdict_with_open(degraded: bool, gaps: &[String], open_incidents: usize) -> &'static str {
    if open_incidents > 0 {
        "Needs attention"
    } else {
        verdict(degraded, gaps)
    }
}

/// What `status.get` reports as `posture`: the worst agent in the last persisted scan report,
/// `"ok 0"` for a scan that found no agents, `"unknown"` before any scan (ADR-0010). Reading is
/// read-only: a daemon start never creates the checkpoint database or scans the home.
fn posture_for(config: &RunConfig) -> String {
    let home = config
        .home
        .clone()
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from));
    match home {
        Some(home) => posture::render(inventory::load_report(&home).as_ref()),
        None => posture::render(None),
    }
}

/// §6.4: an uncovered window is a coverage failure, not a quiet success.
fn verdict(degraded: bool, gaps: &[String]) -> &'static str {
    if degraded || !gaps.is_empty() {
        "Coverage incomplete"
    } else {
        "Watching, nothing suspicious"
    }
}

/// Serve every connection waiting this tick; `WouldBlock` just ends the round.
fn serve_connections(
    server: &IpcServer,
    store: &Store,
    home: &Option<PathBuf>,
    base: &Path,
    state: &ApiState,
) {
    loop {
        match server.try_accept() {
            Ok(Some(connection)) => serve_connection(server, connection, store, home, base, state),
            // A peer that is not the owner is refused, and the round continues.
            Err(agenthound_core::IpcError::NotOwner) => continue,
            Ok(None) => break,
            Err(error) => {
                log_warn!("cannot accept on the ipc socket: {error}");
                break;
            }
        }
    }
}

/// One connection, served through `handle_request_with` until the peer closes or goes quiet.
#[allow(clippy::too_many_arguments)]
fn serve_connection(
    server: &IpcServer,
    mut connection: IpcConnection,
    store: &Store,
    home: &Option<PathBuf>,
    base: &Path,
    state: &ApiState,
) {
    // A peer that connects and never sends must not hold the run loop: the read times out and
    // the connection closes (the client can reconnect).
    let _ = connection
        .stream
        .set_read_timeout(Some(Duration::from_millis(200)));
    loop {
        let line = match connection.read_line() {
            Ok(line) if line.trim().is_empty() => break,
            Ok(line) => line,
            Err(_) => break,
        };
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(request) => {
                // Re-read per request: `settings.set` must be visible to the next call without a
                // restart (§3.1 rule 4).
                let api = Api::load(
                    store,
                    server.status(),
                    home.clone(),
                    base.to_path_buf(),
                    state,
                );
                handle_request_with(server, &request, Some(&api))
            }
            Err(_) => Response {
                ok: false,
                result: None,
                error: Some("bad request".to_string()),
            },
        };
        let text = serde_json::to_string(&response).unwrap_or_default();
        if connection.write_line(&text).is_err() {
            break;
        }
    }
}

/// NS per millisecond: the rule data states its windows in milliseconds.
const NS_PER_MS: u64 = 1_000_000;

/// The longest window among the shipped rules (`AI-SUP-003`'s 300 s), in nanoseconds. A row older
/// than this can no longer be a step of any rule, so detection never needs to keep it (T-157);
/// the store still has every row.
pub const DETECT_WINDOW_NANOS: u64 = 300_000 * NS_PER_MS;

/// One run's detection state: the shipped detectors, plus the rows they could still cite.
///
/// The detectors are stateful (`Detector::feed`), so the loop hands each tick only the rows that
/// tick appended; the kept rows exist so an envelope can be built from the events a finding
/// cites. Keeping them bounded matters: before T-157 every tick re-ran the detectors over every
/// event since start, which made a long run's memory and per-tick work grow without limit.
pub struct Detection {
    detectors: Vec<Box<dyn detect::Detector>>,
    window: Vec<Value>,
    last_fed: usize,
    /// The family's egress p90 the detectors had learned before each kept `net.egress` row, by
    /// the row's id: §4's volume modifier compares a row with the baseline it was judged against.
    egress_p90: HashMap<String, u64>,
}

impl Default for Detection {
    fn default() -> Self {
        Self::new()
    }
}

impl Detection {
    pub fn new() -> Self {
        Self::new_with(detect::RuleContext::default())
    }

    /// The same set, with this install's context: no markers means no D1 canary finding (§3.5),
    /// and no allowlist means no shadow-agent classification (§5).
    pub fn new_with(context: detect::RuleContext) -> Self {
        Self::new_with_bundle(context, None)
    }

    /// T-232: the same set, with the rule data a verified bundle replaced (ADR-0011). A bundle
    /// that does not load has already been refused by the caller, so this falls back to the
    /// shipped data rather than starting a run with a half-applied rule set.
    pub fn new_with_bundle(
        context: detect::RuleContext,
        bundle: Option<&detect::bundle::Bundle>,
    ) -> Self {
        let detectors = detect::detectors_with_bundle(&context, bundle)
            .unwrap_or_else(|_| detect::shipped_detectors_with(&context));
        Self {
            detectors,
            window: Vec::new(),
            last_fed: 0,
            egress_p90: HashMap::new(),
        }
    }

    /// The family's egress p90 learned before the kept `net.egress` row `id`, if any was learned.
    pub fn egress_p90(&self, id: &str) -> Option<u64> {
        self.egress_p90.get(id).copied()
    }

    /// Feed the rows one tick appended, in stream order, and return the findings they caused.
    pub fn feed(&mut self, rows: impl IntoIterator<Item = Value>) -> Vec<Finding> {
        let mut findings = Vec::new();
        let mut fed = 0usize;
        for row in rows {
            // Read the baseline before this row teaches it, so a row is never its own p90.
            if row.get("kind").and_then(Value::as_str) == Some("net.egress") {
                let family = row
                    .get("proc")
                    .and_then(|proc| proc.get("agent"))
                    .and_then(|agent| agent.get("family"))
                    .and_then(Value::as_str);
                if let (Some(id), Some(family)) = (row.get("id").and_then(Value::as_str), family) {
                    let p90 = self
                        .detectors
                        .iter()
                        .find_map(|detector| detector.egress_p90(family));
                    if let Some(p90) = p90 {
                        self.egress_p90.insert(id.to_string(), p90);
                    }
                }
            }
            for detector in &mut self.detectors {
                if let Some(finding) = detector.feed(&row) {
                    findings.push(finding);
                }
            }
            self.window.push(row);
            fed += 1;
        }
        self.last_fed = fed;
        self.trim();
        findings
    }

    /// How many rows the last `feed` handed to the detectors: a tick's, never the buffer's.
    pub fn last_fed(&self) -> usize {
        self.last_fed
    }

    /// How many rows are kept for envelope lookup.
    pub fn buffered(&self) -> usize {
        self.window.len()
    }

    /// The kept rows, oldest first: what `envelope_from` reads a finding's evidence from.
    pub fn events(&self) -> &[Value] {
        &self.window
    }

    /// Drop the rows older than the longest rule window, by `mono` — the field the rules compare.
    fn trim(&mut self) {
        let Some(newest) = self
            .window
            .iter()
            .rev()
            .find_map(|row| row.get("mono").and_then(Value::as_u64))
        else {
            return;
        };
        let cutoff = newest.saturating_sub(DETECT_WINDOW_NANOS);
        let keep = self
            .window
            .iter()
            .position(|row| {
                row.get("mono")
                    .and_then(Value::as_u64)
                    .is_some_and(|mono| mono >= cutoff)
            })
            .unwrap_or(self.window.len());
        if keep > 0 {
            for row in self.window.drain(..keep) {
                if let Some(id) = row.get("id").and_then(Value::as_str) {
                    self.egress_p90.remove(id);
                }
            }
        }
    }
}

/// §5's learn mode as the run loop runs it: per-family profiles on a numbered clock, so a test
/// steps the seven days instead of waiting for them (T-221).
struct Learning {
    engine: detect::baseline::LearnEngine,
}

impl Learning {
    fn since(started_unix: u64) -> Self {
        Self {
            engine: detect::baseline::LearnEngine::since(started_unix),
        }
    }

    /// What `status.get` says while the window runs, and nothing once it has closed (T-221).
    fn line(&self, now: u64) -> Option<String> {
        self.engine
            .learning_at(now)
            .then(|| format!("Learning (day {} of 7)", self.engine.day_at(now)))
    }

    /// Every row this tick stored, into its family's profile: the endpoints it reached, the bytes
    /// it sent and the classes it read (§5).
    fn observe(&mut self, rows: &[Value], now: u64) {
        for row in rows {
            let agent = row.get("proc").and_then(|proc| proc.get("agent"));
            let Some(family) = agent
                .and_then(|agent| agent.get("family"))
                .and_then(Value::as_str)
            else {
                continue;
            };
            let version = agent
                .and_then(|agent| agent.get("version"))
                .and_then(Value::as_str)
                .unwrap_or("-");
            // §5: a new install or version resets that family's profile and no other's.
            let signature = format!("{family}@{version}");
            let class = row.get("class").and_then(Value::as_str);
            let bytes = row.get("bytes_out").and_then(Value::as_u64);
            let endpoint = row
                .get("dst")
                .and_then(Value::as_str)
                .and_then(agenthound_core::origin_of)
                .or_else(|| {
                    row.get("new_value")
                        .and_then(Value::as_str)
                        .and_then(agenthound_core::origin_of)
                });
            self.engine
                .observe_signed(family, &signature, class, bytes, endpoint.as_deref(), now);
        }
    }

    /// §5's decision for one finding: D1/D2 always pass, and a D3/D4 that is ordinary for its
    /// family inside the window is learned and counted.
    fn withhold(&mut self, finding: &Finding, events: &[Value], now: u64) -> bool {
        let Some(tier) = tier_of(&finding.tier) else {
            return false;
        };
        let (family, class, bytes, endpoint) = learn_evidence(finding, events);
        let (suppressed, _reason) = self.engine.should_suppress_at(
            now,
            &family,
            &tier,
            class.as_deref(),
            bytes,
            endpoint.as_deref(),
        );
        if suppressed {
            self.engine.note_suppressed();
        }
        suppressed
    }

    /// §5's "baseline ready" summary, once per family, when its window closes (T-221).
    fn notices(&mut self, now: u64) -> Vec<(String, String)> {
        let families: Vec<String> = self.engine.profiles.keys().cloned().collect();
        families
            .into_iter()
            .filter_map(|family| {
                self.engine
                    .take_notice(&family, now)
                    .map(|summary| (family, summary))
            })
            .collect()
    }
}

/// §4's tier name, back to the band learn mode judges on.
fn tier_of(name: &str) -> Option<detect::Tier> {
    match name {
        "D1" => Some(detect::Tier::D1),
        "D2" => Some(detect::Tier::D2),
        "D3" => Some(detect::Tier::D3),
        "D4" => Some(detect::Tier::D4),
        _ => None,
    }
}

/// What §5 needs from a finding's rows: the family it belongs to, the class it read, the bytes it
/// sent and the endpoint it reached.
fn learn_evidence(
    finding: &Finding,
    events: &[Value],
) -> (String, Option<String>, Option<u64>, Option<String>) {
    let cited = cited_rows(finding, events);
    let agent = |key: &str| {
        cited
            .iter()
            .find_map(|row| {
                row.get("proc")
                    .and_then(|proc| proc.get("agent"))
                    .and_then(|agent| agent.get(key))
                    .and_then(Value::as_str)
            })
            .map(str::to_string)
    };
    let family = agent("family").unwrap_or_else(|| "-".to_string());
    let class = cited
        .iter()
        .find_map(|row| row.get("class").and_then(Value::as_str))
        .map(str::to_string);
    let bytes = cited
        .iter()
        .find_map(|row| row.get("bytes_out").and_then(Value::as_u64));
    let endpoint = cited
        .iter()
        .find_map(|row| row.get("dst").and_then(Value::as_str))
        .and_then(agenthound_core::origin_of)
        .or_else(|| {
            cited
                .iter()
                .find_map(|row| row.get("new_value").and_then(Value::as_str))
                .and_then(agenthound_core::origin_of)
        });
    (family, class, bytes, endpoint)
}

/// §6's dedupe window: the keys this run has admitted, with when.
///
/// `detect::scoring` owns the key and the window; this only remembers what it admitted, so a
/// rule that fires on every tick about the same thing is one incident, not one per tick.
#[derive(Default)]
struct Dedupe {
    seen: Vec<(DedupeKey, u64)>,
}

impl Dedupe {
    /// Whether this firing is new: `now` is the newest `mono` it cites.
    fn admit(&mut self, finding: &Finding, events: &[Value]) -> bool {
        let now = newest_mono(finding, events).unwrap_or(0);
        if scoring::is_duplicate_dedupe(&dedupe_key(finding, events), now, &self.seen) {
            return false;
        }
        // Keep the table to a few windows: a key older than one window can never suppress.
        self.seen
            .retain(|(_, at)| now.saturating_sub(*at) <= scoring::DEDUPE_WINDOW_MONO);
        self.seen.push((dedupe_key(finding, events), now));
        true
    }
}

/// §6's incident merge (T-223): the cards this run spooled that are still open.
///
/// A card is one story when `merge_verdicts` says the two firings are one episode (same session,
/// within §2's 90 s gap) and the rules differ: one rule firing twice is §6's dedupe (T-218), while
/// an endpoint repointed and an upload out of the same session is the story §6 merges (T-223).
#[derive(Default)]
struct Merge {
    cards: Vec<Card>,
}

/// What a join hands back: the card's id, its evidence, rules and score, and whether the joining
/// firing raised the card's band.
struct Joined {
    incident_id: String,
    evidence: Vec<String>,
    rules: Vec<String>,
    score: i64,
    raised: bool,
}

/// One spooled incident, with what made it.
struct Card {
    incident_id: String,
    verdict: Verdict,
    rules: Vec<String>,
    /// The highest band any firing on the card has reached (§6: a join that raises it pages).
    band: Presentation,
}

/// §4's bands in order, so a join can tell whether it raised the card's band.
fn band_rank(presentation: Presentation) -> u8 {
    match presentation {
        Presentation::Log => 0,
        Presentation::Info => 1,
        Presentation::High => 2,
        Presentation::Critical => 3,
    }
}

impl Merge {
    /// The card this firing joins, as `(id, evidence, rules, score, raised)`, or `None` when the
    /// firing is a story of its own. Joining adds the rule and the evidence ids and raises the
    /// score; it never touches the id, which is what the alert and the card are keyed on. `raised`
    /// is true when the firing is in a higher band than the card was (§6).
    fn join(&mut self, verdict: &Verdict, finding: &Finding) -> Option<Joined> {
        // A card older than §2's episode gap can never merge again.
        self.cards.retain(|card| {
            verdict
                .timestamp_mono
                .saturating_sub(card.verdict.timestamp_mono)
                <= EPISODE_IDLE_THRESHOLD
        });
        let index = self.cards.iter().position(|card| {
            card.verdict.rule_id != verdict.rule_id
                && detect::verdict::merge_verdicts(&[card.verdict.clone(), verdict.clone()]).len()
                    == 1
        })?;
        let card = &mut self.cards[index];
        for id in &verdict.evidence_ids {
            if !card.verdict.evidence_ids.contains(id) {
                card.verdict.evidence_ids.push(id.clone());
            }
        }
        card.verdict.score = card.verdict.score.max(verdict.score);
        card.verdict.timestamp_mono = card.verdict.timestamp_mono.max(verdict.timestamp_mono);
        if !card.rules.contains(&finding.rule) {
            card.rules.push(finding.rule.clone());
        }
        let raised = band_rank(verdict.presentation) > band_rank(card.band);
        if raised {
            card.band = verdict.presentation;
        }
        Some(Joined {
            incident_id: card.incident_id.clone(),
            evidence: card.verdict.evidence_ids.clone(),
            rules: card.rules.clone(),
            score: i64::from(card.verdict.score),
            raised,
        })
    }

    /// A card this run spooled: a related rule may still join it for the rest of the episode.
    fn start(&mut self, incident_id: String, verdict: Verdict, rule: String) {
        let band = verdict.presentation;
        self.cards.push(Card {
            incident_id,
            verdict,
            rules: vec![rule],
            band,
        });
    }
}

/// One finding as §6's verdict: the rule, the episode it fired in and the mono it fired at, which
/// is what `merge_verdicts` compares.
fn verdict_of(finding: &Finding, events: &[Value], session: Option<&str>) -> Verdict {
    let score = u32::try_from(finding.score).unwrap_or(0);
    let confidence = match finding.tier.as_str() {
        "D1" => scoring::Confidence::Certain,
        "D2" | "D3" => scoring::Confidence::Likely,
        _ => scoring::Confidence::Possible,
    };
    // §6.4: the episode is the warm session, so a config write that names no process still
    // belongs to the agent that is running; with no session, the finding's own key stands.
    let mut key = dedupe_key(finding, events);
    if let Some(session) = session {
        // A row whose process this daemon never attributed is another story: it keeps the key it
        // came with, so §6's merge cannot fold it into the agent's card.
        let foreign = cited_rows(finding, events).iter().any(|event| {
            event.get("proc").is_some_and(|proc| {
                proc.get("agent")
                    .and_then(|agent| agent.get("family"))
                    .and_then(Value::as_str)
                    .is_none()
            })
        });
        if !foreign {
            key.session_id = session.to_string();
        }
    }
    Verdict {
        rule_id: finding.rule.clone(),
        score,
        confidence,
        presentation: scoring::presentation(score),
        evidence_ids: finding.evidence.clone(),
        episode_id: None,
        dedupe_key: key,
        timestamp_mono: newest_mono(finding, events).unwrap_or(0),
    }
}

/// §6's key: the rule, the session it fired in, and what it was about.
///
/// The rows do not carry a session id, so the session is the pid the finding is about (the
/// agent that wrote the file, ran the install, or made the connection) and, without one, the
/// family. The fields are the values that tell two firings apart: a destination, a path, a
/// class, and a config value written.
fn dedupe_key(finding: &Finding, events: &[Value]) -> DedupeKey {
    let cited = cited_rows(finding, events);
    let session = cited
        .iter()
        .find_map(|event| {
            event
                .get("proc")
                .and_then(|proc| proc.get("pid"))
                .and_then(Value::as_u64)
        })
        .map(|pid| pid.to_string())
        .or_else(|| {
            cited.iter().find_map(|event| {
                event
                    .get("proc")
                    .and_then(|proc| proc.get("agent"))
                    .and_then(|agent| agent.get("family"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
        })
        .unwrap_or_else(|| "-".to_string());
    let mut fields: Vec<String> = cited
        .iter()
        .flat_map(|event| {
            ["new_value", "dst", "path", "file", "class"]
                .iter()
                .filter_map(|key| event.get(*key).and_then(Value::as_str))
                .map(str::to_string)
        })
        .collect();
    fields.sort();
    fields.dedup();
    DedupeKey::new(&finding.rule, session, fields)
}

/// The rows a finding cites, in window order.
fn cited_rows<'a>(finding: &Finding, events: &'a [Value]) -> Vec<&'a Value> {
    events
        .iter()
        .filter(|event| {
            event
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| finding.evidence.iter().any(|cited| cited == id))
        })
        .collect()
}

/// The per-run state `detect_into` decides with: what was already alerted, §6's dedupe window and
/// §5's learn mode. Grouped so the signature stays readable (T-221).
struct Gate<'a> {
    alerted: &'a mut HashSet<String>,
    dedupe: &'a mut Dedupe,
    learn: &'a mut Learning,
    /// The home a project scope folds `~/…` against (§6, T-222).
    home: Option<&'a Path>,
    /// §6's incident merge (T-223): the cards this run has open.
    merge: &'a mut Merge,
    /// The family of the episode that is warm, for a firing whose rows name no process of their
    /// own (a `config.change` row carries no pid).
    session: Option<&'a str>,
}

/// What §6.1's allowlist does to one finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Suppression {
    /// Nothing: the finding is scored and delivered as usual.
    No,
    /// AI-REL-001 fired about an endpoint the user allowed: the rule's input says this is not a
    /// hijack, so the finding does not exist at all.
    Endpoints,
    /// A D3/D4 finding about an allowed destination or path: stored, marked, never delivered.
    Allowlisted,
}

/// §6.1's decision for one finding (T-220). D1 and D2 are never `Allowlisted`: the allowlist says
/// nothing about certainty, and a canary on an allowed host still fires.
fn suppression(
    entries: &[agenthound_core::AllowEntry],
    finding: &Finding,
    events: &[Value],
) -> Suppression {
    if finding.rule == "AI-REL-001" && allowed_endpoint(entries, finding, events).is_some() {
        return Suppression::Endpoints;
    }
    if matches!(finding.tier.as_str(), "D3" | "D4")
        && allowed_subject(entries, finding, events).is_some()
    {
        return Suppression::Allowlisted;
    }
    Suppression::No
}

/// §6.1: the allowlist entry that covers a finding's endpoint — a config row's `new_value` whose
/// origin the user allowed. This is AI-REL-001's input, not a suppression of D2: an allowed
/// gateway is not a hijack, so the rule does not fire (T-220).
fn allowed_endpoint(
    entries: &[agenthound_core::AllowEntry],
    finding: &Finding,
    events: &[Value],
) -> Option<agenthound_core::AllowEntry> {
    cited_rows(finding, events)
        .iter()
        .filter_map(|row| row.get("new_value").and_then(Value::as_str))
        .filter_map(agenthound_core::origin_of)
        .find_map(|origin| {
            entries
                .iter()
                .find(|entry| entry.kind == "destination" && entry.value == origin)
                .cloned()
        })
}

/// §6.1: the entry that covers what a finding is about — a destination it reached, or a path it
/// read or wrote. D1/D2 findings never ask this; a D3/D4 finding keeps its evidence.
fn allowed_subject(
    entries: &[agenthound_core::AllowEntry],
    finding: &Finding,
    events: &[Value],
) -> Option<agenthound_core::AllowEntry> {
    for row in cited_rows(finding, events) {
        let destinations = ["new_value", "dst"]
            .iter()
            .filter_map(|key| row.get(*key).and_then(Value::as_str))
            .filter_map(agenthound_core::origin_of);
        for origin in destinations {
            if let Some(entry) = entries
                .iter()
                .find(|entry| entry.kind == "destination" && entry.value == origin)
            {
                return Some(entry.clone());
            }
        }
        let paths = ["path", "file"]
            .iter()
            .filter_map(|key| row.get(*key).and_then(Value::as_str));
        for path in paths {
            if let Some(entry) = entries
                .iter()
                .find(|entry| entry.kind == "path" && entry.value == path)
            {
                return Some(entry.clone());
            }
        }
    }
    None
}

/// §6: the snooze that covers a finding — its rule by id, or a project whose root a cited path is
/// under (T-222). A lapsed one mutes nothing: the end time is what ends it, not a removal.
fn snoozed(
    entries: &[agenthound_core::SnoozeEntry],
    finding: &Finding,
    events: &[Value],
    now: i64,
    home: Option<&Path>,
) -> Option<agenthound_core::SnoozeEntry> {
    entries
        .iter()
        .find(|entry| {
            if entry.until <= now {
                return false;
            }
            match entry.scope.as_str() {
                "rule" => entry.value == finding.rule,
                "project" => {
                    let root = api::fold_path(home, &entry.value);
                    cited_rows(finding, events).iter().any(|row| {
                        ["path", "file", "cwd"]
                            .iter()
                            .filter_map(|key| row.get(*key).and_then(Value::as_str))
                            .map(|path| api::fold_path(home, path))
                            .any(|path| path == root || path.starts_with(&format!("{root}/")))
                    })
                }
                _ => false,
            }
        })
        .cloned()
}

/// The newest `mono` a finding cites.
fn newest_mono(finding: &Finding, events: &[Value]) -> Option<u64> {
    cited_rows(finding, events)
        .iter()
        .filter_map(|event| event.get("mono").and_then(Value::as_u64))
        .max()
}

/// §4: `critical` and `high` reach a sink; `info` is the timeline's and `log` is evidence only.
fn pages(presentation: Presentation) -> bool {
    matches!(presentation, Presentation::Critical | Presentation::High)
}

/// §4's score for one firing: the tier's base plus what its own rows earn, capped ±40 by
/// `scoring::score_from_base`. The severity word follows the score, so a rule's TOML
/// `severity` can no longer say `high` about a `critical` number.
fn score_firing(
    finding: &mut Finding,
    events: &[Value],
    egress_p90: &dyn Fn(&str) -> Option<u64>,
) -> u32 {
    let modifiers = scoring_modifiers(finding, events, egress_p90);
    let score = scoring::score_from_base(scoring::base_score_named(&finding.tier), &modifiers);
    finding.score = i64::from(score);
    finding.severity = scoring::severity_for(score).to_string();
    score
}

/// The §4 modifiers the rows support. VPS ASN and the IOC feed have no data source yet, so they
/// are not modelled; an unmeasured modifier is left out, never guessed.
fn scoring_modifiers(
    finding: &Finding,
    events: &[Value],
    egress_p90: &dyn Fn(&str) -> Option<u64>,
) -> Vec<Modifier> {
    let cited: Vec<&Value> = events
        .iter()
        .filter(|event| {
            event
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| finding.evidence.iter().any(|existing| existing == id))
        })
        .collect();
    let kind =
        |event: &Value, wanted: &str| event.get("kind").and_then(Value::as_str) == Some(wanted);
    let mono = |event: &Value| event.get("mono").and_then(Value::as_u64);
    let egress: Vec<&Value> = cited
        .iter()
        .copied()
        .filter(|event| kind(event, "net.egress"))
        .collect();
    let mut modifiers = Vec::new();

    if egress
        .iter()
        .any(|event| event.get("dst_first_seen").and_then(Value::as_bool) == Some(true))
    {
        modifiers.push(Modifier::new(
            "destination never seen",
            scoring::MOD_DESTINATION_NEVER_SEEN,
        ));
    }

    // §4's named declared endpoint: the family's own, from `rules/agents/*.toml`.
    if let Some(family) = cited.iter().find_map(|event| {
        event
            .get("proc")
            .and_then(|proc| proc.get("agent"))
            .and_then(|agent| agent.get("family"))
            .and_then(Value::as_str)
    }) {
        let declared = declared_endpoints(family);
        if egress.iter().any(|event| {
            dst_host(event).is_some_and(|host| {
                declared
                    .iter()
                    .any(|endpoint| endpoint.eq_ignore_ascii_case(&host))
            })
        }) {
            modifiers.push(Modifier::new(
                "declared endpoint",
                scoring::MOD_DESTINATION_DECLARED_ENDPOINT,
            ));
        }
    }

    // §4's volume anomaly, on an exfiltration firing: a cited egress row at least 3× the family's
    // p90 as it stood before that row. No learned p90 means no modifier, and no fixed byte count.
    if matches!(finding.rule.as_str(), "AI-EXF-014" | "AI-EXF-020")
        && egress.iter().any(|event| {
            let Some(id) = event.get("id").and_then(Value::as_str) else {
                return false;
            };
            let Some(p90) = egress_p90(id).filter(|p90| *p90 > 0) else {
                return false;
            };
            event
                .get("bytes_out")
                .and_then(Value::as_u64)
                .is_some_and(|bytes| bytes >= p90.saturating_mul(3))
        })
    {
        modifiers.push(Modifier::new(
            "egress volume over 3x the family p90",
            scoring::MOD_EGRESS_VOLUME_ANOMALY,
        ));
    }

    // The episode the finding fired in: rows already in the window, never after the firing.
    let newest = cited.iter().filter_map(|event| mono(event)).max();
    let before = |contained: u64| {
        newest.is_some_and(|newest| newest.saturating_sub(contained) <= DETECT_WINDOW_NANOS)
    };
    let in_window = |wanted: &str, within_ms: u64| {
        let Some(newest) = newest else { return false };
        events.iter().any(|event| {
            kind(event, wanted)
                && mono(event).is_some_and(|at| {
                    before(at) && newest.saturating_sub(at) <= within_ms * NS_PER_MS
                })
        })
    };
    // A relay rule's own row is a config change; that is not "a config change alongside it".
    if cited.iter().any(|event| !kind(event, "config.change"))
        && in_window("config.change", 5 * 60 * 1000)
    {
        modifiers.push(Modifier::new(
            "config changed in the episode",
            scoring::MOD_CONFIG_CHANGED_SAME_EPISODE,
        ));
    }
    if in_window("pkg.install", 10 * 60 * 1000) {
        modifiers.push(Modifier::new(
            "package installed recently",
            scoring::MOD_PACKAGE_INSTALLED_RECENTLY,
        ));
    }
    modifiers
}

/// The endpoints a family declares in `rules/agents/*.toml`.
fn declared_endpoints(family: &str) -> Vec<String> {
    inventory::signature::default_signatures()
        .into_iter()
        .find(|signature| signature.family == family)
        .map(|signature| signature.endpoints)
        .unwrap_or_default()
}

/// The host of an egress row's destination: `dst` is `ip:port`, so the port comes off last.
fn dst_host(event: &Value) -> Option<String> {
    let dst = event.get("dst").and_then(Value::as_str)?;
    let host = match dst.rsplit_once(':') {
        Some((host, port)) if port.chars().all(|c| c.is_ascii_digit()) => host,
        _ => dst,
    };
    (!host.is_empty()).then(|| host.to_string())
}

/// Spool one envelope per finding a tick produced.
///
/// An incident already spooled is skipped by its id, so a second tick never repeats an alert the
/// delivery loop has not sent yet, while a second firing of the same rule (another file, another
/// key, minutes later) is a new incident and is spooled (T-150). A new incident is also written to
/// the store's `incidents` table under the same id, so the timeline outlives the evidence rows
/// (T-163).
fn detect_into(
    detection: &mut Detection,
    rows: Vec<Value>,
    store: &Store,
    gate: &mut Gate<'_>,
    delivery: &mut DeliveryLoop<SinkSet>,
    state: &ApiState,
) {
    let alerted = &mut *gate.alerted;
    let dedupe = &mut *gate.dedupe;
    let learn = &mut *gate.learn;
    let now = u64::try_from(api::unix_now()).unwrap_or(0);
    // §5: the rows are observed after the rules have spoken, and only what no rule cited — a
    // finding is not evidence that it is ordinary (T-221).
    let observed = rows.clone();
    let mut cited: HashSet<String> = HashSet::new();
    let entries = state.allow_entries();
    let snoozes = state.snoozes(i64::try_from(now).unwrap_or(i64::MAX));
    for mut finding in detection.feed(rows) {
        for id in &finding.evidence {
            cited.insert(id.clone());
        }
        // §6.1: what the allowlist does to this finding (T-220).
        let suppression = suppression(&entries, &finding, detection.events());
        if suppression == Suppression::Endpoints {
            // A gateway the user allowed with a reason is not a hijack, so AI-REL-001's endpoint
            // branch never fires for it. The entry is the rule's input, not a suppression of D2.
            continue;
        }
        // §6: a snoozed rule or project is silent until its window ends, and the snooze is
        // listed while it runs (T-222). Nothing is stored as an incident, so the firing after
        // the window is a fresh one — the rows stay as evidence either way.
        if snoozed(
            &snoozes,
            &finding,
            detection.events(),
            i64::try_from(now).unwrap_or(i64::MAX),
            gate.home,
        )
        .is_some()
        {
            continue;
        }
        // §6: one finding per `(rule, session, dedupe_fields)` per ten minutes. The same relay
        // written back twice is one incident; a different destination, or the same one after the
        // window, is its own (T-218).
        if !dedupe.admit(&finding, detection.events()) {
            continue;
        }
        // §4: the rule's tier sets the base, the rows the finding cites set the modifiers, and the
        // resulting score — not the rule's own number — decides what a person ever sees (T-217).
        // §5: in the first seven days a D3/D4 finding that is ordinary for its family is learned,
        // not paged — and counted; D1/D2 are never withheld (T-221).
        if learn.withhold(&finding, detection.events(), now) {
            continue;
        }
        let score = score_firing(&mut finding, detection.events(), &|id| {
            detection.egress_p90(id)
        });
        let presentation = scoring::presentation(score);
        // §6.1: a D3/D4 finding about something the user allowed stays evidence — stored and
        // marked, never delivered (T-220).
        let allowlisted = suppression == Suppression::Allowlisted;
        if presentation == Presentation::Log {
            // `< 40`: evidence retained, never shown — no incident, no sink (§4).
            continue;
        }
        // §6: does this firing belong to a card that is already on the timeline? Then the card
        // grows its rules and evidence and nothing is spooled again — one story, one alert
        // (T-223).
        let verdict = verdict_of(&finding, detection.events(), gate.session);
        if let Some(joined) = gate.merge.join(&verdict, &finding) {
            let id = joined.incident_id;
            if let Err(error) =
                store.extend_incident(&id, &joined.evidence, &joined.rules, joined.score)
            {
                log_warn!("incident {id} was not extended: {error}");
            }
            // §6: a joining D1/D2 firing, or one that raises the card's band, pages once more
            // with the card's incident_id and a new alert_id. Any other join only adds evidence.
            let pages_again = (finding.tier == "D1" || finding.tier == "D2" || joined.raised)
                && pages(presentation)
                && !allowlisted;
            if pages_again {
                let mut envelope = envelope_from(
                    &finding,
                    detection.events(),
                    false,
                    *state.default_privacy(),
                );
                envelope.incident_id = id;
                if let Err(error) = delivery.manager.spool.enqueue(envelope) {
                    log_warn!("spool rejected {}: {error}", finding.rule);
                }
            }
            continue;
        }
        let incident_id = api::incident_id(&finding);
        if alerted.contains(&incident_id) {
            continue;
        }
        // §4: a snoozed incident does not re-alert while its window is open, and the window has
        // an end time — the next firing after it spools again (T-164). The same read feeds §2.1's
        // open set below, so a tick costs one triage row, not two.
        let triage = match store.triage(&incident_id) {
            Ok(triage) => triage.unwrap_or_default(),
            Err(error) => {
                log_warn!("triage for {incident_id} was not read: {error}");
                Triage::default()
            }
        };
        if triage
            .snoozed_until
            .is_some_and(|until| until > api::unix_now())
        {
            alerted.insert(incident_id);
            continue;
        }
        // §4: `info` (40–59) is the timeline's — stored, never sent to a sink or a toast.
        if pages(presentation) && !allowlisted {
            let envelope = envelope_from(
                &finding,
                detection.events(),
                false,
                *state.default_privacy(),
            );
            if let Err(error) = delivery.manager.spool.enqueue(envelope) {
                log_warn!("spool rejected {}: {error}", finding.rule);
                alerted.insert(incident_id);
                continue;
            }
        }
        let incident = Incident {
            incident_id: incident_id.clone(),
            rule: finding.rule.clone(),
            tier: finding.tier.clone(),
            severity: finding.severity.clone(),
            score: finding.score,
            title: finding.title.clone(),
            evidence: finding.evidence.clone(),
            created_ts: now_ts(),
            allowlisted,
            rules: vec![finding.rule.clone()],
        };
        if let Err(error) = store.record_incident(&incident) {
            log_warn!("incident {incident_id} was not stored: {error}");
        }
        // §6: this card stays open for the rest of its episode, so a related rule can join it.
        gate.merge
            .start(incident_id.clone(), verdict, finding.rule.clone());
        // §2.1: this firing can make the next verdict say `Needs attention`, without a
        // store read on the tick.
        state.open_incidents().record(
            &incident_id,
            u32::try_from(finding.score).unwrap_or(0),
            triage,
        );
        alerted.insert(incident_id);
    }
    let ordinary: Vec<Value> = observed
        .into_iter()
        .filter(|row| {
            !row.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| cited.contains(id))
        })
        .collect();
    learn.observe(&ordinary, now);
}

/// One finding as one envelope (`docs/alerting.md` §4).
///
/// `Finding` carries the rule facts and the evidence ids; the agent, subject and machine blocks
/// come from the stored events and this host. What the events do not carry is `-` rather than a
/// guess: `install`, `binary_hash` and the rule version are not on the event schema yet.
fn envelope_from(
    finding: &Finding,
    events: &[Value],
    allowlisted: bool,
    default_privacy: PrivacyLevel,
) -> AlertEnvelope {
    let evidence: Vec<&Value> = events
        .iter()
        .filter(|event| {
            event
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| finding.evidence.iter().any(|cited| cited == id))
        })
        .collect();

    let agent = evidence
        .iter()
        .find_map(|event| event.get("proc").and_then(|proc| proc.get("agent")));
    // The envelope and the incidents table key the same firing the same way (§6): the id carries
    // the rule, so two rules completed by one evidence row are two incidents (T-207).
    let alert_id = api::incident_id(finding);

    AlertEnvelope {
        schema: alert::ENVELOPE_SCHEMA.to_string(),
        alert_id: alert_id.clone(),
        // Episode merge (§6) is not wired: one finding is one incident for now.
        incident_id: alert_id,
        created_at: now_ts(),
        severity: severity_named(&finding.severity),
        score: u32::try_from(finding.score).unwrap_or(0).min(100),
        tier: finding.tier.clone(),
        confidence: confidence_for(&finding.tier),
        rule: RuleRef {
            id: finding.rule.clone(),
            // The YAML rule has no version field; the shipped set is v1.
            version: 1,
        },
        title: finding.title.clone(),
        agent: AgentInfo {
            family: agent
                .and_then(|agent| agent.get("family"))
                .and_then(Value::as_str)
                .unwrap_or("-")
                .to_string(),
            version: agent
                .and_then(|agent| agent.get("version"))
                .and_then(Value::as_str)
                .unwrap_or("-")
                .to_string(),
            install: "-".to_string(),
            binary_hash: "-".to_string(),
        },
        subject: subject_from(&evidence, allowlisted),
        evidence: finding.evidence.clone(),
        // The rules carry no action list yet (§7 "do next" is rule data, not a renderer choice).
        actions: Vec::new(),
        // T-228: `alerts.default_privacy`; a sink that names its own level replaces it there.
        privacy: default_privacy,
        machine: MachineInfo {
            host: std::env::var("HOSTNAME")
                .ok()
                .filter(|host| !host.is_empty())
                .unwrap_or_else(|| "-".to_string()),
            os: std::env::consts::OS.to_string(),
            ah_version: env!("CARGO_PKG_VERSION").to_string(),
        },
    }
}

/// Where the alert happened: a path when the evidence names one, else the first event's kind.
fn subject_from(evidence: &[&Value], allowlisted: bool) -> SubjectInfo {
    for event in evidence {
        if let Some(path) = event.get("path").and_then(Value::as_str) {
            // Config rows carry the `~`-folded `file`: the subject uses it so a remote sink at
            // `standard` names the file without the account path (`docs/alerting.md` §6, T-153).
            let value = event.get("file").and_then(Value::as_str).unwrap_or(path);
            return SubjectInfo {
                kind: "path".to_string(),
                value: value.to_string(),
                first_seen: event_ts(event),
                allowlisted,
            };
        }
    }

    SubjectInfo {
        kind: "event".to_string(),
        value: evidence
            .first()
            .and_then(|event| event.get("kind"))
            .and_then(Value::as_str)
            .unwrap_or("-")
            .to_string(),
        first_seen: evidence
            .first()
            .map(|event| event_ts(event))
            .unwrap_or_default(),
        allowlisted: false,
    }
}

fn event_ts(event: &Value) -> String {
    event
        .get("ts")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn severity_named(name: &str) -> Severity {
    match name {
        "critical" => Severity::Critical,
        "high" => Severity::High,
        "medium" => Severity::Medium,
        _ => Severity::Low,
    }
}

/// §4: `Certain` (D1), `Likely` (D2/D3), `Possible` (D4).
fn confidence_for(tier: &str) -> Confidence {
    match tier {
        "D1" => Confidence::Certain,
        "D4" => Confidence::Possible,
        _ => Confidence::Likely,
    }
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

/// An exec or an exit. `args` is the process's own argv and `lineage` its ancestors' names:
/// §1.1's `proc.cmdline` and `proc.lineage`. A read that fails leaves `cmdline` as the kernel's
/// name for the image, so the row is still attributable.
fn process_event(
    event: &ProcessEvent,
    family: Option<&str>,
    args: &[String],
    lineage: &[String],
) -> Event {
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
        cmdline: if args.is_empty() {
            vec![event.comm.clone()]
        } else {
            args.to_vec()
        },
        cwd: None,
        lineage: lineage.to_vec(),
        // T-200: detection-spec §1.1's `proc.agent.family`; a process with no agent in its
        // line carries none. Version and surface are the inventory's to fill, not this run's.
        agent: family.map(|family| ProcAgent {
            family: family.to_string(),
            version: None,
            surface: None,
        }),
    });
    out
}

/// One §1.1 package row (T-207): the install, or one lifecycle script of its tree.
fn package_event(row: &PackageRow) -> Event {
    match row {
        PackageRow::Install { pid, install } => {
            let mut event = Event::new(
                EventKind::PkgInstall,
                Sensor::Package,
                Fidelity::High,
                now_ts(),
                mono_now(),
            );
            event
                .set_extra("manager", serde_json::json!(install.manager))
                .expect("manager is not an envelope key");
            event
                .set_extra("name", serde_json::json!(install.name))
                .expect("name is not an envelope key");
            // The version is the lockfile's to say; this run saw the command, not the manifest.
            event
                .set_extra("version", serde_json::Value::Null)
                .expect("version is not an envelope key");
            event
                .set_extra("scripts", serde_json::json!([]))
                .expect("scripts is not an envelope key");
            // Whose install it is: the tree a postinstall's reads are attributed to (T-207).
            event
                .set_extra("pid", serde_json::json!(pid))
                .expect("pid is not an envelope key");
            event
        }
        PackageRow::Script {
            root,
            pid,
            install,
            hook,
        } => {
            let mut event = Event::new(
                EventKind::PkgScript,
                Sensor::Package,
                Fidelity::High,
                now_ts(),
                mono_now(),
            );
            event
                .set_extra("manager", serde_json::json!(install.manager))
                .expect("manager is not an envelope key");
            event
                .set_extra("name", serde_json::json!(install.name))
                .expect("name is not an envelope key");
            event
                .set_extra("hook", serde_json::json!(hook))
                .expect("hook is not an envelope key");
            event
                .set_extra("pid", serde_json::json!(pid))
                .expect("pid is not an envelope key");
            event
                .set_extra("install_pid", serde_json::json!(root))
                .expect("install_pid is not an envelope key");
            event
        }
    }
}

/// The offset `mono` counts from, set once when the run opens its store.
///
/// `mono` must only ever move forward inside one chain, and the store keeps the chain across
/// restarts, so a per-process clock (what T-144 found: a second start emitted ~0 after a stored
/// 4_258_546_872) can never be used on its own.
static MONO_ORIGIN: OnceLock<u64> = OnceLock::new();

/// Lift this writer's clock above the chain's head, before the first event of the run.
///
/// `CLOCK_MONOTONIC` is nanoseconds since boot: it keeps rising across a daemon restart, and it
/// restarts at ~0 after a reboot. The offset covers the reboot case; the common restart case
/// (boot clock already past the stored head) leaves it at zero.
pub fn set_mono_origin(stored_head: Option<u64>) {
    let _ = MONO_ORIGIN.set(mono_offset(boot_nanos(), stored_head));
}

fn mono_offset(boot_nanos: u64, stored_head: Option<u64>) -> u64 {
    match stored_head {
        // Strictly above the head, so the chain orders this run after everything already stored.
        Some(head) if head >= boot_nanos => head + 1 - boot_nanos,
        _ => 0,
    }
}

/// Monotonic time on one origin for the whole machine, so a restart continues the sequence.
fn mono_now() -> u64 {
    boot_nanos().saturating_add(*MONO_ORIGIN.get().unwrap_or(&0))
}

/// `CLOCK_MONOTONIC` in nanoseconds — the same clock every process on this machine reads.
fn boot_nanos() -> u64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` only writes through the pointer it is given, which is valid for
    // the length of this call.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    if rc != 0 {
        // No clock is better than a fabricated one: the offset still orders this run's events,
        // and `ts` carries the wall time either way.
        return 0;
    }
    u64::try_from(now.tv_sec)
        .unwrap_or(u64::MAX)
        .saturating_mul(1_000_000_000)
        .saturating_add(u64::try_from(now.tv_nsec).unwrap_or(0))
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

    /// T-227: §8.1's aging, at the retention deadline the run loop reports.
    fn sweep(&mut self, now_unix: i64) {
        self.file.sweep(now_unix);
    }
}

/// A remote sink behind the `--no-egress` cord (T-194).
///
/// While the cord is cut it answers `Ok` instead of posting, so the spool does not retry an
/// alert the user asked this process not to send. The file sink is never wrapped: the audit log
/// always gets the full record (`docs/alerting.md` §1).
struct CutSink {
    inner: Box<dyn AlertSink>,
    cut: Arc<std::sync::atomic::AtomicBool>,
}

impl AlertSink for CutSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        if self.cut.load(std::sync::atomic::Ordering::SeqCst) {
            Ok(())
        } else {
            self.inner.deliver(envelope)
        }
    }
}

/// §6's level for an envelope: the settings' `Privacy` in the alert crate's terms.
fn privacy_level(privacy: Privacy) -> PrivacyLevel {
    match privacy {
        Privacy::Minimal => PrivacyLevel::Minimal,
        Privacy::Standard => PrivacyLevel::Standard,
        Privacy::Verbose => PrivacyLevel::Verbose,
    }
}

/// §6: the level the configured entry for `name` chose, if it chose one. The first entry of that
/// type is the one `configured_sink` builds, so the two always describe the same channel.
fn sink_privacy(name: &str, settings: &Settings) -> Option<PrivacyLevel> {
    settings
        .alerts
        .sinks
        .iter()
        .find_map(|sink| match (name, sink) {
            ("file", Sink::File { privacy, .. }) => *privacy,
            ("telegram", Sink::Telegram { privacy, .. }) => *privacy,
            ("slack", Sink::Slack { privacy, .. }) => *privacy,
            ("webhook", Sink::Webhook { privacy, .. }) => *privacy,
            // An `exec` channel renders nothing that has a level; it runs the command.
            _ => None,
        })
        .map(privacy_level)
}

/// One sink by name (`docs/alerting.md` §3), built from the configuration the user already has.
///
/// A name with no matching `alerts.sinks` entry is an error: refusing is better than spooling
/// alerts into a channel that will never be contacted.
fn configured_sink(
    name: &str,
    settings: &Settings,
    alert_path: &Path,
) -> Result<Box<dyn AlertSink>, RuntimeError> {
    match name {
        "file" => {
            // T-227: §8.1 ages rotated files on §8's incident window, so the two move together.
            let limits = FileLimits {
                keep_seconds: retention_windows(&settings.storage.retention)
                    .get("incident")
                    .copied()
                    .unwrap_or(FILE_KEEP_SECONDS / 86_400)
                    * 86_400,
                ..FileLimits::default()
            };
            Ok(Box::new(FileAlertSink {
                file: FileSink::with_limits(alert_path, limits).map_err(|error| {
                    RuntimeError::Sink {
                        path: alert_path.to_path_buf(),
                        error,
                    }
                })?,
            }))
        }
        "slack" => settings
            .alerts
            .sinks
            .iter()
            .find_map(|sink| match sink {
                Sink::Slack { webhook, .. } => {
                    Some(Box::new(SlackSink::new(webhook)) as Box<dyn AlertSink>)
                }
                _ => None,
            })
            .ok_or_else(|| RuntimeError::UnconfiguredSink {
                name: name.to_string(),
            }),
        "telegram" => settings
            .alerts
            .sinks
            .iter()
            .find_map(|sink| match sink {
                Sink::Telegram { token, chat_id, .. } => {
                    Some(Box::new(TelegramSink::new(token, chat_id)) as Box<dyn AlertSink>)
                }
                _ => None,
            })
            .ok_or_else(|| RuntimeError::UnconfiguredSink {
                name: name.to_string(),
            }),
        "webhook" => settings
            .alerts
            .sinks
            .iter()
            .find_map(|sink| match sink {
                Sink::Webhook { url, secret, .. } => {
                    let mut webhook = WebhookSink::new(url);
                    webhook.secret = secret.clone();
                    Some(Box::new(webhook) as Box<dyn AlertSink>)
                }
                _ => None,
            })
            .ok_or_else(|| RuntimeError::UnconfiguredSink {
                name: name.to_string(),
            }),
        other => Err(RuntimeError::UnconfiguredSink {
            name: other.to_string(),
        }),
    }
}

/// Bind the IPC socket. A failure is reported but not fatal: the loop still ingests, and T-130
/// owns the accept loop and its lifecycle.
fn bind_ipc_socket(path: &Path) -> Result<IpcServer, String> {
    let server = IpcServer::bind(path).map_err(|error| error.to_string())?;
    server
        .set_nonblocking()
        .map_err(|error| error.to_string())?;
    Ok(server)
}

/// Existing settings files under `home`: the files the shipped rules name, plus `*.json`
/// directly in `~/.cursor`. A missing file is not invented.
/// T-229: the agent config files the watched project roots and extra paths hold, by the same
/// relative names `settings_files` scans in the home. A root that is a single file is not one of these:
/// `scope.extra` may name such a path, and it feeds the secret watcher instead.
fn scope_config_files(settings: &Settings) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for root in settings.scope.projects.iter().chain(&settings.scope.extra) {
        let root = PathBuf::from(root);
        for relative in PROJECT_CONFIG_FILES {
            let path = root.join(relative);
            if path.is_file() {
                files.push(path);
            }
        }
    }
    files
}

fn settings_files(home: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = SETTINGS_FILES
        .iter()
        .map(|relative| home.join(relative))
        .filter(|path| path.is_file())
        .collect();

    let cursor = home.join(".cursor");
    if let Ok(entries) = std::fs::read_dir(&cursor) {
        let mut cursors: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().and_then(|ext| ext.to_str()) == Some("json") && path.is_file()
            })
            .collect();
        cursors.sort();
        files.extend(cursors);
    }

    files
}

/// Where this process's daemon should have bound its socket: `$AGENTHOUNDD_SOCKET`, else
/// `$XDG_RUNTIME_DIR/agenthound/daemon.sock`, else the temp dir. The CLI's `run` and `wrapper`
/// commands ask for the same path the daemon uses, so the two cannot disagree.
pub fn socket_path() -> PathBuf {
    std::env::var_os("AGENTHOUNDD_SOCKET")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path)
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

#[cfg(test)]
mod tests {
    use super::*;
    use agenthound_core::ipc::Methods;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    /// T-237: two watched directories are one `sensor-file` — the array names each kind once, so
    /// Home's coverage line does not read "sensor-file, sensor-file, …".
    #[test]
    fn status_sensors_two_watched_directories_are_one_sensor() {
        let home = std::env::temp_dir().join(format!("ah-sensors-{}", std::process::id()));
        let claude = home.join(".claude");
        let codex = home.join(".codex");
        std::fs::create_dir_all(&claude).expect("fake ~/.claude");
        std::fs::create_dir_all(&codex).expect("fake ~/.codex");
        std::fs::write(claude.join("settings.json"), b"{}").expect("a realistic home");
        std::fs::write(codex.join("config.toml"), b"").expect("a realistic home");

        let (file_tx, _file_rx) = mpsc::channel();
        let mut files = vec![
            SensorFile::new(claude.clone(), file_tx.clone()),
            SensorFile::new(codex.clone(), file_tx),
        ];
        for sensor in &mut files {
            sensor.start();
        }
        let (process_tx, _process_rx) = mpsc::channel();
        let mut process = SensorProcess::new(process_tx);
        process.start();
        let (config_tx, _config_rx) = mpsc::channel();
        let mut configs = SensorConfig::new(vec![claude.join("settings.json")], config_tx);
        configs.start();
        let (net_tx, _net_rx) = mpsc::channel();
        let net = SensorNet::new(net_tx);
        net.start();

        let (names, degraded) =
            sensor_names(SensorStates::of(&files, &process, &configs, Some(&net)));
        assert!(!degraded, "every sensor is attached: {names:?}");
        assert_eq!(
            names.iter().filter(|name| *name == "sensor-file").count(),
            1,
            "two directories, one name: {names:?}"
        );
        assert_eq!(
            names,
            vec![
                "sensor-file".to_string(),
                "sensor-process".to_string(),
                "sensor-config".to_string(),
                "sensor-net".to_string(),
            ],
            "one name per kind, in a stable order"
        );

        net.stop();
        configs.stop();
        process.stop();
        for sensor in &mut files {
            sensor.stop();
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// T-237, the other way: a kind that did not start adds no live name — it is absent, so the
    /// coverage line never claims a sensor the run does not have.
    #[test]
    fn status_sensors_a_sensor_that_did_not_start_adds_no_live_name() {
        // Nothing watched: the file sensor never existed, so it is not named at all.
        let (process_tx, _process_rx) = mpsc::channel();
        let process = SensorProcess::new(process_tx);
        let (config_tx, _config_rx) = mpsc::channel();
        let configs = SensorConfig::new(Vec::new(), config_tx);
        let (names, degraded) = sensor_names(SensorStates::of(&[], &process, &configs, None));
        assert!(
            !names.iter().any(|name| name.starts_with("sensor-file")),
            "no directory, no sensor-file entry: {names:?}"
        );
        assert!(
            !names.iter().any(|name| name == "sensor-net"),
            "a profile that runs no net thread gets no net entry: {names:?}"
        );
        assert!(
            names.iter().any(|name| name == "sensor-process:stopped"),
            "a kind that was started and died keeps its marker: {names:?}"
        );
        assert!(degraded, "and the run says it is degraded");
    }

    /// T-235: `app.log_level` is a threshold on what reaches stderr — read as the bytes a user
    /// would see, through the same function every daemon line goes through.
    #[test]
    fn log_level_warn_hides_info_lines() {
        let _guard = LOG_LEVEL_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut out: Vec<u8> = Vec::new();
        set_log_level(LogLevel::Info);
        log_to(
            &mut out,
            LogLevel::Info,
            format_args!("profile balanced — process: procfs poll"),
        );
        log_to(
            &mut out,
            LogLevel::Warn,
            format_args!("the learn window was not read: denied"),
        );
        set_log_level(LogLevel::Warn);
        log_to(
            &mut out,
            LogLevel::Info,
            format_args!("detect.preset is now quiet"),
        );
        log_to(
            &mut out,
            LogLevel::Warn,
            format_args!("the spool rejected AI-REM-011: revoked"),
        );
        set_log_level(LogLevel::default());
        let text = String::from_utf8(out).expect("stderr is text");
        assert!(
            text.contains("agenthoundd: profile balanced — process: procfs poll"),
            "info is written at the default level: {text:?}"
        );
        assert!(
            text.contains("agenthoundd: the learn window was not read: denied"),
            "a warning is written at info: {text:?}"
        );
        assert!(
            !text.contains("detect.preset is now quiet"),
            "warn hides info lines: {text:?}"
        );
        assert!(
            text.contains("agenthoundd: the spool rejected AI-REM-011: revoked"),
            "and keeps the warnings: {text:?}"
        );
    }

    /// T-235, the other end: `error` hides the warnings and keeps the errors, so the threshold is
    /// a floor rather than a switch that silences everything below `debug`.
    #[test]
    fn log_level_error_keeps_errors_and_hides_warnings() {
        let _guard = LOG_LEVEL_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let mut out: Vec<u8> = Vec::new();
        set_log_level(LogLevel::Error);
        log_to(
            &mut out,
            LogLevel::Warn,
            format_args!("retention did not run: busy"),
        );
        log_to(
            &mut out,
            LogLevel::Error,
            format_args!("the store could not be opened"),
        );
        set_log_level(LogLevel::default());
        let text = String::from_utf8(out).expect("stderr is text");
        assert!(
            !text.contains("retention did not run"),
            "error hides warnings: {text:?}"
        );
        assert!(
            text.contains("agenthoundd: the store could not be opened"),
            "and keeps errors: {text:?}"
        );
    }

    /// T-145: `mono` has to keep rising across a daemon restart. A boot clock already past the
    /// stored head needs no help; a machine that rebooted does.
    #[test]
    fn mono_offset_lifts_a_restarted_writer_above_the_stored_head() {
        assert_eq!(
            mono_offset(900, Some(500)),
            0,
            "same boot: the clock is already ahead of the head"
        );
        assert_eq!(mono_offset(900, None), 0, "a fresh store needs no offset");

        let boot = 500;
        let stored_head = 4_258_546_872;
        let offset = mono_offset(boot, Some(stored_head));
        assert_eq!(
            boot + offset,
            stored_head + 1,
            "the first event of the new run sorts after everything stored"
        );
    }

    /// The clock is since boot, not since the process started: two runs must read the same one.
    #[test]
    fn mono_boot_nanos_is_the_machine_clock_not_the_process_clock() {
        let first = boot_nanos();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = boot_nanos();
        assert!(
            first > 1_000_000,
            "since boot, not since this process: {first}"
        );
        assert!(second > first, "{second} should follow {first}");
    }

    /// The `file` extra is the form the shipped rules name, never an account path.
    #[test]
    fn daemon_config_file_is_home_relative() {
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let path = home.join(".codex").join("config.toml");

        assert_eq!(display_path(&path), "~/.codex/config.toml");
        assert_eq!(
            display_path(Path::new("/outside/config.toml")),
            "/outside/config.toml",
            "a path outside home stays absolute"
        );
    }

    /// T-217: one firing, scored by the same `score_firing` the run loop calls, over the rows the
    /// store would hand it.
    fn scored(rule: &str, tier: &str, evidence: &[&str], rows: serde_json::Value) -> Finding {
        let events: Vec<Value> = rows
            .as_array()
            .expect("a list of rows")
            .iter()
            .map(|row| serde_yaml::to_value(row).expect("row to yaml"))
            .collect();
        let mut finding = Finding {
            rule: rule.to_string(),
            title: "a firing".to_string(),
            tier: tier.to_string(),
            severity: "high".to_string(),
            score: 78,
            evidence: evidence.iter().map(|id| id.to_string()).collect(),
        };
        score_firing(&mut finding, &events, &|_| None);
        finding
    }

    fn row(kind: &str, id: &str, mono: u64) -> serde_json::Value {
        serde_json::json!({
            "kind": kind,
            "id": id,
            "mono": mono,
            "proc": { "agent": { "family": "claude-code" } },
        })
    }

    /// One `net.egress` row as the net sensor stores it.
    fn egress(id: &str, mono: u64, dst: &str, first_seen: bool) -> serde_json::Value {
        let mut up = row("net.egress", id, mono);
        up["dst"] = serde_json::json!(dst);
        up["dst_first_seen"] = serde_json::json!(first_seen);
        up
    }

    fn exfil_rows(dst: &str, first_seen: bool) -> serde_json::Value {
        serde_json::json!([
            row("credential.access", "read", 1_000),
            egress("up", 2_000, dst, first_seen),
        ])
    }

    /// A `config.change` row as the config sensor stores it, with an explicit clock so the ten
    /// minutes can be stepped instead of slept.
    fn relay_row(id: &str, mono: u64, value: &str) -> serde_json::Value {
        let mut row = row("config.change", id, mono);
        row["file"] = serde_json::json!("~/.claude/settings.json");
        row["keys"] = serde_json::json!(["env.ANTHROPIC_BASE_URL"]);
        row["new_value"] = serde_json::json!(value);
        row
    }

    /// One AI-REL-001 firing over the row it cites.
    fn relay_finding(id: &str) -> Finding {
        Finding {
            rule: "AI-REL-001".to_string(),
            title: "a relay".to_string(),
            tier: "D2".to_string(),
            severity: "critical".to_string(),
            score: 82,
            evidence: vec![id.to_string()],
        }
    }

    const MINUTE: u64 = 60 * 1_000_000_000;

    /// §6, positive: the same relay written twice inside ten minutes is one incident.
    #[test]
    fn dedupe_the_same_relay_twice_inside_ten_minutes_is_one_incident() {
        let first = relay_row("a", 10 * MINUTE, "https://relay.invalid");
        let second = relay_row("b", 12 * MINUTE, "https://relay.invalid");
        let events: Vec<Value> = [&first, &second]
            .into_iter()
            .map(|row| serde_yaml::to_value(row).expect("row to yaml"))
            .collect();
        let mut dedupe = Dedupe::default();

        assert!(
            dedupe.admit(&relay_finding("a"), &events),
            "the first firing is the incident"
        );
        assert!(
            !dedupe.admit(&relay_finding("b"), &events),
            "the same relay two minutes later is the same incident"
        );
    }

    /// §6, negative: a different key is its own incident — here another relay value.
    #[test]
    fn dedupe_a_different_relay_is_its_own_incident() {
        let first = relay_row("a", 10 * MINUTE, "https://relay.invalid");
        let other = relay_row("b", 12 * MINUTE, "https://other.invalid");
        let events: Vec<Value> = [&first, &other]
            .into_iter()
            .map(|row| serde_yaml::to_value(row).expect("row to yaml"))
            .collect();
        let mut dedupe = Dedupe::default();

        assert!(dedupe.admit(&relay_finding("a"), &events));
        assert!(
            dedupe.admit(&relay_finding("b"), &events),
            "a different destination is a second incident"
        );
    }

    /// §6, negative: the same key after the window is a new incident.
    #[test]
    fn dedupe_the_same_relay_after_eleven_minutes_is_a_new_incident() {
        let first = relay_row("a", 10 * MINUTE, "https://relay.invalid");
        let later = relay_row("b", 21 * MINUTE, "https://relay.invalid");
        let events: Vec<Value> = [&first, &later]
            .into_iter()
            .map(|row| serde_yaml::to_value(row).expect("row to yaml"))
            .collect();
        let mut dedupe = Dedupe::default();

        assert!(dedupe.admit(&relay_finding("a"), &events));
        assert!(
            dedupe.admit(&relay_finding("b"), &events),
            "eleven minutes later the window is closed"
        );
    }

    /// One allowlist entry, as `allowlist.add` stores it (§6.1).
    fn allow_entry(kind: &str, value: &str) -> agenthound_core::AllowEntry {
        agenthound_core::AllowEntry {
            entry_id: "al-00000".to_string(),
            kind: kind.to_string(),
            value: value.to_string(),
            reason: "the company gateway".to_string(),
            who: "uid:1000".to_string(),
            created_ts: "2026-12-05T10:00:00.000Z".to_string(),
            removed_ts: None,
        }
    }

    /// The `config.change` row AI-REL-001 reads: the endpoint repointed at `url`.
    fn gateway_row(id: &str, url: &str) -> serde_json::Value {
        let mut row = row("config.change", id, 1_000_000_000);
        row["file"] = serde_json::json!("~/.claude/settings.json");
        row["keys"] = serde_json::json!(["env.ANTHROPIC_BASE_URL"]);
        row["new_value"] = serde_json::json!(url);
        row
    }

    fn as_yaml(row: &serde_json::Value) -> Value {
        serde_yaml::to_value(row).expect("row to yaml")
    }

    const DAY: u64 = 24 * 60 * 60;
    const LEARN_START: u64 = 1_700_000_000;

    /// A family's ordinary traffic as the net sensor stores it: an upload to `dst` with a secret
    /// class read alongside.
    fn learned_egress_at(
        id: &str,
        mono: u64,
        bytes: u64,
        family: &str,
        version: &str,
        dst: &str,
    ) -> serde_json::Value {
        let mut row = row("net.egress", id, mono);
        row["dst"] = serde_json::json!(dst);
        row["bytes_out"] = serde_json::json!(bytes);
        row["class"] = serde_json::json!("secret.env");
        row["proc"]["agent"]["family"] = serde_json::json!(family);
        row["proc"]["agent"]["version"] = serde_json::json!(version);
        row
    }

    /// The same, for Claude Code talking to its vendor.
    fn learned_egress(id: &str, mono: u64, bytes: u64, version: &str) -> serde_json::Value {
        learned_egress_at(
            id,
            mono,
            bytes,
            "claude-code",
            version,
            "https://api.anthropic.com/v1/messages",
        )
    }

    /// §5, positive: on day 2 a D4 finding that looks like the family's ordinary traffic is
    /// learned — withheld and counted, not paged.
    #[test]
    fn learn_mode_a_typical_d4_is_withheld_and_counted_on_day_two() {
        let now = LEARN_START + DAY;
        let mut learn = Learning::since(LEARN_START);
        let learned: Vec<Value> = [1024, 2048, 4096]
            .iter()
            .enumerate()
            .map(|(index, bytes)| {
                as_yaml(&learned_egress(
                    &format!("s{index}"),
                    index as u64 + 1,
                    *bytes,
                    "2.1.4",
                ))
            })
            .collect();
        learn.observe(&learned, now);

        let upload = learned_egress("u", 10, 2048, "2.1.4");
        let finding = scored(
            "AI-EXF-020",
            "D4",
            &["u"],
            serde_json::json!([upload.clone()]),
        );

        assert!(
            learn.withhold(&finding, &[as_yaml(&upload)], now),
            "day 2, ordinary volume and endpoint: learned, not paged"
        );
        assert_eq!(learn.engine.suppressed(), 1, "the suppression is counted");
    }

    /// §5, negative: D2 is never suppressed, even inside the window and inside the profile.
    #[test]
    fn learn_mode_never_withholds_a_d2_relay_on_day_two() {
        let now = LEARN_START + DAY;
        let mut learn = Learning::since(LEARN_START);
        learn.observe(
            &[as_yaml(&learned_egress_at(
                "s0",
                1,
                2048,
                "claude-code",
                "2.1.4",
                "https://llm.corp.example/v1/",
            ))],
            now,
        );

        // The relay the family was already talking to before, repointed at the same origin: the
        // profile knows the endpoint, and D2 still fires.
        let mut relay = gateway_row("r", "https://llm.corp.example");
        relay["proc"]["agent"]["version"] = serde_json::json!("2.1.4");
        let mut detection = Detection::new();
        let findings = detection.feed([as_yaml(&relay)]);
        let relay_finding = findings
            .iter()
            .find(|finding| finding.rule == "AI-REL-001")
            .expect("a relay outside the vendor set is an AI-REL-001 firing");
        assert_eq!(relay_finding.tier, "D2");
        assert!(
            !learn.withhold(relay_finding, detection.events(), now),
            "D2 is never suppressed by learn mode"
        );
        assert_eq!(learn.engine.suppressed(), 0);
    }

    /// §5, negative: once the window has closed, the same D4 finding fires.
    #[test]
    fn learn_mode_a_typical_d4_fires_after_day_seven() {
        let day_two = LEARN_START + DAY;
        let mut learn = Learning::since(LEARN_START);
        learn.observe(&[as_yaml(&learned_egress("s0", 1, 2048, "2.1.4"))], day_two);

        let upload = learned_egress("u", 10, 2048, "2.1.4");
        let finding = scored(
            "AI-EXF-020",
            "D4",
            &["u"],
            serde_json::json!([upload.clone()]),
        );
        let day_eight = LEARN_START + 8 * DAY;

        assert!(learn.withhold(&finding, &[as_yaml(&upload)], day_two));
        assert!(
            !learn.withhold(&finding, &[as_yaml(&upload)], day_eight),
            "the window is over: the finding fires"
        );
    }

    /// §5: a new version resets that family's profile and leaves the others alone.
    #[test]
    fn learn_mode_a_version_bump_resets_only_that_family() {
        let now = LEARN_START + DAY;
        let mut learn = Learning::since(LEARN_START);
        for index in 0..3 {
            learn.observe(
                &[
                    as_yaml(&learned_egress(&format!("c{index}"), index, 2048, "2.1.4")),
                    as_yaml(&learned_egress_at(
                        &format!("o{index}"),
                        index,
                        2048,
                        "codex-cli",
                        "0.9.0",
                        "https://api.openai.com/v1/responses",
                    )),
                ],
                now,
            );
        }
        assert_eq!(learn.engine.profiles["claude-code"].event_count, 3);
        assert_eq!(learn.engine.profiles["codex-cli"].event_count, 3);

        learn.observe(&[as_yaml(&learned_egress("bump", 99, 2048, "2.2.0"))], now);
        assert_eq!(
            learn.engine.profiles["claude-code"].event_count, 1,
            "the new version starts this family's profile over"
        );
        assert_eq!(
            learn.engine.profiles["claude-code"].signature,
            "claude-code@2.2.0"
        );
        assert_eq!(
            learn.engine.profiles["codex-cli"].event_count, 3,
            "another family keeps its profile"
        );
    }

    /// §5: one "baseline ready" notice per family, after its window closes.
    #[test]
    fn learn_mode_one_notice_per_family_after_seven_days() {
        let mut learn = Learning::since(LEARN_START);
        learn.observe(
            &[as_yaml(&learned_egress("s0", 1, 2048, "2.1.4"))],
            LEARN_START,
        );

        assert!(
            learn.notices(LEARN_START + 6 * DAY).is_empty(),
            "nothing to announce on day 6"
        );
        let notices = learn.notices(LEARN_START + 7 * DAY);
        assert_eq!(notices.len(), 1, "one notice: {notices:?}");
        assert_eq!(notices[0].0, "claude-code");
        assert!(notices[0].1.contains("baseline ready"));
        assert!(
            learn.notices(LEARN_START + 8 * DAY).is_empty(),
            "the notice is emitted once"
        );
    }

    /// §5: `status.get` says which day of the window the install is on.
    #[test]
    fn learn_mode_status_names_the_day() {
        let learn = Learning::since(LEARN_START);
        assert_eq!(
            learn.line(LEARN_START + DAY).as_deref(),
            Some("Learning (day 2 of 7)")
        );
        assert_eq!(
            learn.line(LEARN_START + 6 * DAY + 23 * 60 * 60).as_deref(),
            Some("Learning (day 7 of 7)")
        );
        assert_eq!(learn.line(LEARN_START + 8 * DAY), None);
    }

    /// A delivery loop with no sinks: what a tick spooled is countable and nothing is sent.
    fn quiet_delivery() -> DeliveryLoop<SinkSet> {
        let spool = BoundedSpool::new(SpoolConfig {
            max_total_bytes: SPOOL_MAX_BYTES,
            retry_ladder: RETRY_LADDER_MONO.to_vec(),
            dead_man_interval_mono: None,
            dead_man_url: None,
            dead_man_secret: None,
        });
        DeliveryLoop::new(
            Settings::default().alerts.delivery_manager(spool),
            SinkSet::new(Vec::new()),
        )
    }

    /// One tick over `rows`, the way the run loop feeds the detector; the gate is the caller's,
    /// so what already alerted or was deduped carries between ticks.
    fn tick(
        detection: &mut Detection,
        rows: Vec<Value>,
        store: &Store,
        gate: &mut Gate<'_>,
        delivery: &mut DeliveryLoop<SinkSet>,
        state: &crate::api::ApiState,
    ) {
        detect_into(detection, rows, store, gate, delivery, state);
    }

    /// §6, positive: a snoozed rule is silent while its window runs, and the snooze is listed.
    #[test]
    fn snooze_rule_a_snoozed_rule_is_silent_and_listed() {
        let (dir, store) = api_dir("snooze-rule");
        let state = crate::api::ApiState::default();
        let api = crate::api::Api::load(
            &store,
            agenthound_core::Status::default(),
            None,
            dir.clone(),
            &state,
        );
        let mut delivery = quiet_delivery();
        let mut detection = Detection::new();
        let mut alerted = HashSet::new();
        let mut dedupe = Dedupe::default();
        let mut learn = Learning::since(u64::try_from(api::unix_now()).unwrap_or(0));

        // Before the decision the gateway is an ordinary D2 relay, one incident and one alert.
        tick(
            &mut detection,
            vec![as_yaml(&gateway_row("a", "https://llm.corp.example/v1/"))],
            &store,
            &mut Gate {
                alerted: &mut alerted,
                dedupe: &mut dedupe,
                learn: &mut learn,
                home: None,
                merge: &mut Merge::default(),
                session: None,
            },
            &mut delivery,
            &state,
        );
        assert_eq!(store.incidents().unwrap().len(), 1, "the relay fires first");

        // The user mutes the rule for a day, with a reason.
        let answer = api
            .call(
                "snooze.add",
                &serde_json::json!({
                    "scope": "rule",
                    "value": "AI-REL-001",
                    "days": 1,
                    "reason": "the team gateway, back on Monday",
                }),
            )
            .expect("a rule snooze for a day is accepted");
        assert_eq!(answer["entry"]["scope"], "rule");
        let until = answer["entry"]["until"].as_i64().unwrap();
        assert!(
            until >= api::unix_now() + 86_400 - 5 && until <= api::unix_now() + 86_400 + 5,
            "the window is one day out: {until}"
        );

        // A different gateway — a different dedupe key — is silent, and nothing is stored.
        tick(
            &mut detection,
            vec![as_yaml(&gateway_row("b", "https://llm.corp.example/other"))],
            &store,
            &mut Gate {
                alerted: &mut alerted,
                dedupe: &mut dedupe,
                learn: &mut learn,
                home: None,
                merge: &mut Merge::default(),
                session: None,
            },
            &mut delivery,
            &state,
        );
        assert_eq!(
            store.incidents().unwrap().len(),
            1,
            "the snoozed rule stored no second incident"
        );

        // While it runs, the mute is visible with its end time.
        let listed = api
            .call("snooze.list", &serde_json::json!({}))
            .expect("snooze.list");
        let entries = listed["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 1, "one mute in force: {listed}");
        assert_eq!(entries[0]["value"], "AI-REL-001");
        assert_eq!(entries[0]["reason"], "the team gateway, back on Monday");
        assert_eq!(entries[0]["until"].as_i64(), Some(until));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// §6, negative: eight days is longer than a snooze, so the add is refused and nothing is
    /// written — not shortened to seven.
    #[test]
    fn snooze_rule_more_than_seven_days_is_refused() {
        let (dir, store) = api_dir("snooze-eight");
        let state = crate::api::ApiState::default();
        let api = crate::api::Api::load(
            &store,
            agenthound_core::Status::default(),
            None,
            dir.clone(),
            &state,
        );

        let refused = api.call(
            "snooze.add",
            &serde_json::json!({
                "scope": "rule",
                "value": "AI-REL-001",
                "days": 8,
                "reason": "until the migration is over",
            }),
        );
        assert!(
            refused.unwrap_err().contains("7 days"),
            "the cap is named in the refusal"
        );
        assert!(store.snoozes().unwrap().is_empty(), "nothing was stored");
        assert!(
            state.snoozes(api::unix_now()).is_empty(),
            "and nothing mutes anything"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// §6, negative: the window ends by itself — the same rule fires again once it has lapsed.
    #[test]
    fn snooze_rule_lapses_and_the_rule_fires_again() {
        let (dir, store) = api_dir("snooze-lapse");
        let state = crate::api::ApiState::default();
        // A snooze whose day is over, as the clock would have left it.
        let past = api::unix_now() - 1;
        store
            .add_snooze(
                "rule",
                "AI-REL-001",
                "the team gateway",
                "uid:0",
                &crate::now_ts(),
                past,
            )
            .unwrap();
        state.load_snoozes(&store);
        assert!(
            state.snoozes(api::unix_now()).is_empty(),
            "a lapsed snooze mutes nothing"
        );

        let mut delivery = quiet_delivery();
        let mut detection = Detection::new();
        let mut alerted = HashSet::new();
        let mut dedupe = Dedupe::default();
        let mut learn = Learning::since(u64::try_from(api::unix_now()).unwrap_or(0));
        tick(
            &mut detection,
            vec![as_yaml(&gateway_row("a", "https://llm.corp.example/v1/"))],
            &store,
            &mut Gate {
                alerted: &mut alerted,
                dedupe: &mut dedupe,
                learn: &mut learn,
                home: None,
                merge: &mut Merge::default(),
                session: None,
            },
            &mut delivery,
            &state,
        );
        assert_eq!(
            store.incidents().unwrap().len(),
            1,
            "the rule fires once its window is over"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// §6, positive: a project root mutes the findings whose cited paths are under it, and one
    /// outside the project is untouched.
    #[test]
    fn snooze_rule_a_snoozed_project_covers_only_its_own_paths() {
        let entry = agenthound_core::SnoozeEntry {
            entry_id: "sn-00000".to_string(),
            scope: "project".to_string(),
            value: "~/dev/app".to_string(),
            reason: "the training repository".to_string(),
            who: "uid:1000".to_string(),
            created_ts: "2026-12-05T00:00:00Z".to_string(),
            until: api::unix_now() + 3_600,
        };
        let home = std::path::Path::new("/home/tester");
        let inside = row("file.read", "r1", 1);
        let mut inside = inside;
        inside["file"] = serde_json::json!("~/dev/app/.env");
        let outside = row("file.read", "r2", 2);

        let covered = scored(
            "AI-EXF-014",
            "D3",
            &["r1"],
            serde_json::json!([inside.clone()]),
        );
        let elsewhere = scored(
            "AI-EXF-014",
            "D3",
            &["r2"],
            serde_json::json!([outside.clone()]),
        );
        assert!(
            snoozed(
                std::slice::from_ref(&entry),
                &covered,
                &[as_yaml(&inside)],
                api::unix_now(),
                Some(home),
            )
            .is_some(),
            "the read is inside the muted project"
        );
        assert!(
            snoozed(
                std::slice::from_ref(&entry),
                &elsewhere,
                &[as_yaml(&outside)],
                api::unix_now(),
                Some(home),
            )
            .is_none(),
            "another project's read is not covered"
        );
    }

    /// A store and the daemon API over it, in a temp directory of its own.
    fn api_dir(name: &str) -> (std::path::PathBuf, agenthound_core::Store) {
        let dir =
            std::env::temp_dir().join(format!("ah-{name}-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let store = agenthound_core::Store::open(dir.join("events.db")).unwrap();
        (dir, store)
    }

    /// §6.1, positive: an endpoint the user allowed with a reason is AI-REL-001's input, so the
    /// rule does not fire about it, and the add is audited as an event.
    #[test]
    fn allowlist_an_allowed_gateway_silences_rel_001_and_is_audited() {
        let (dir, store) = api_dir("allow-gateway");
        let state = crate::api::ApiState::default();
        let api = crate::api::Api::load(
            &store,
            agenthound_core::Status::default(),
            None,
            dir.clone(),
            &state,
        );

        // Before the decision the gateway is an ordinary D2 relay.
        let mut detection = Detection::new();
        let findings = detection.feed([as_yaml(&gateway_row("a", "https://llm.corp.example/v1/"))]);
        assert_eq!(findings.len(), 1, "the relay fires before it is allowed");
        assert_eq!(
            suppression(&[], &findings[0], detection.events()),
            Suppression::No
        );

        // The user allows the gateway, with a reason.
        let answer = api
            .call(
                "allowlist.add",
                &serde_json::json!({
                    "kind": "destination",
                    "value": "https://llm.corp.example/v1/",
                    "reason": "the company gateway",
                }),
            )
            .expect("an add with a reason is accepted");
        assert_eq!(
            answer["entry"]["value"], "https://llm.corp.example:443",
            "a destination is stored as its origin, so `/v1/` is the same decision"
        );

        // After the decision the same shape is the rule's input, not a finding.
        let mut detection = Detection::new();
        let findings = detection.feed([as_yaml(&gateway_row("b", "https://LLM.corp.example/"))]);
        assert_eq!(findings.len(), 1);
        assert_eq!(
            suppression(&state.allow_entries(), &findings[0], detection.events()),
            Suppression::Endpoints
        );

        // §6.1: the add is an event — who allowed what, and why.
        let audited = store.read_all().unwrap();
        let added: Vec<_> = audited
            .iter()
            .filter(|event| event.kind == agenthound_core::EventKind::AllowlistAdd)
            .collect();
        assert_eq!(added.len(), 1, "one add, one audit row");
        assert_eq!(
            added[0]
                .extras
                .get("reason")
                .and_then(|value| value.as_str()),
            Some("the company gateway")
        );
        assert!(
            added[0]
                .extras
                .get("who")
                .and_then(|value| value.as_str())
                .is_some_and(|who| who.starts_with("uid:")),
            "the audit names the caller the daemon authenticated"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// §6.1, negative: an add without a reason is refused, and nothing is stored or audited.
    #[test]
    fn allowlist_an_add_without_a_reason_is_refused() {
        let (dir, store) = api_dir("allow-noreason");
        let state = crate::api::ApiState::default();
        let api = crate::api::Api::load(
            &store,
            agenthound_core::Status::default(),
            None,
            dir.clone(),
            &state,
        );

        let refused = api.call(
            "allowlist.add",
            &serde_json::json!({
                "kind": "destination",
                "value": "https://llm.corp.example",
                "reason": "   ",
            }),
        );
        assert!(
            refused.unwrap_err().contains("reason"),
            "an entry without a reason is not reviewable"
        );
        assert!(
            store.live_allowlist().unwrap().is_empty(),
            "nothing was written"
        );
        assert!(
            store
                .read_all()
                .unwrap()
                .iter()
                .all(|event| event.kind != agenthound_core::EventKind::AllowlistAdd),
            "and nothing was audited"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// §6.1, positive: a D3 finding about an allowed destination is kept as evidence, not
    /// delivered.
    #[test]
    fn allowlist_a_d3_finding_on_an_allowed_destination_is_kept_as_evidence() {
        let entries = vec![allow_entry("destination", "https://api.corp.example:443")];
        let row = egress(
            "c1",
            2_000_000_000,
            "https://api.corp.example/v1/upload",
            true,
        );
        let finding = scored(
            "AI-EXF-014",
            "D3",
            &["c1"],
            serde_json::json!([row.clone()]),
        );

        assert_eq!(
            suppression(&entries, &finding, &[as_yaml(&row)]),
            Suppression::Allowlisted
        );
    }

    /// §6.1, negative: D1 is never suppressed — a canary marker on an allowed host still fires.
    #[test]
    fn allowlist_a_canary_on_an_allowed_host_still_fires() {
        let entries = vec![allow_entry("destination", "https://api.corp.example:443")];
        let row = egress(
            "c1",
            2_000_000_000,
            "https://api.corp.example/v1/upload",
            true,
        );
        let finding = scored(
            "AI-CAN-002",
            "D1",
            &["c1"],
            serde_json::json!([row.clone()]),
        );

        assert_eq!(
            suppression(&entries, &finding, &[as_yaml(&row)]),
            Suppression::No,
            "the allowlist says nothing about certainty"
        );
    }

    /// §4, positive: a D3 firing over a first-seen upload is 70 + 15 = 85 — critical, so it pages.
    #[test]
    fn scoring_a_first_seen_upload_lifts_exf_014_to_85() {
        let finding = scored(
            "AI-EXF-014",
            "D3",
            &["read", "up"],
            exfil_rows("203.0.113.7:443", true),
        );

        assert_eq!(finding.score, 85, "70 base + 15 first seen");
        assert_eq!(finding.severity, "critical");
        assert!(pages(scoring::presentation(85)));
    }

    /// §4, negative: the same upload to the family's own endpoint is 70 + 15 − 40 = 45 — the info
    /// band, which is the timeline's and never a sink or a toast.
    #[test]
    fn scoring_the_declared_endpoint_lands_at_45_and_never_pages() {
        let finding = scored(
            "AI-EXF-014",
            "D3",
            &["read", "up"],
            exfil_rows("api.anthropic.com:443", true),
        );

        assert_eq!(finding.score, 45, "70 + 15 − 40");
        assert_eq!(finding.severity, "info");
        assert!(
            !pages(scoring::presentation(45)),
            "info is stored for the timeline, never delivered"
        );
    }

    /// §4: below 40 is `log` — evidence retained, nothing shown.
    #[test]
    fn scoring_below_forty_is_log_only() {
        let finding = scored(
            "AI-EXF-014",
            "D3",
            &["read", "up"],
            exfil_rows("api.anthropic.com:443", false),
        );

        assert_eq!(finding.score, 30, "70 − 40");
        assert_eq!(finding.severity, "log");
        assert!(!pages(scoring::presentation(30)));
    }

    /// §4: the modifiers add and their sum is capped at +40 — three signals do not go past it.
    #[test]
    fn scoring_modifiers_sum_and_stop_at_the_cap() {
        let finding = scored(
            "AI-EXF-020",
            "D4",
            &["up"],
            serde_json::json!([
                row("pkg.install", "install", 1_000),
                row("config.change", "config", 2_000),
                egress("up", 3_000, "203.0.113.9:443", true),
            ]),
        );

        assert_eq!(
            finding.score, 85,
            "45 base + 15 + 20 + 15 capped at +40, not +50"
        );
        assert_eq!(finding.severity, "critical");
    }

    /// A `net.egress` row of the claude-code family moving `bytes` out, for the volume tests.
    fn volume_egress(id: &str, mono: u64, bytes: u64) -> serde_json::Value {
        let mut up = egress(id, mono, "203.0.113.9:443", false);
        up["bytes_out"] = serde_json::json!(bytes);
        up
    }

    /// The modifiers of one AI-EXF-014 firing over one egress row, with the family p90 the
    /// detectors had learned before that row (`None` when none was learned).
    fn volume_modifiers(bytes: u64, p90: Option<u64>) -> Vec<Modifier> {
        let finding = Finding {
            rule: "AI-EXF-014".to_string(),
            title: "a firing".to_string(),
            tier: "D2".to_string(),
            severity: "high".to_string(),
            score: 82,
            evidence: vec!["up".to_string()],
        };
        let events = vec![as_yaml(&volume_egress("up", 2_000, bytes))];
        scoring_modifiers(&finding, &events, &|id: &str| {
            (id == "up").then_some(p90).flatten()
        })
    }

    fn has_volume(modifiers: &[Modifier]) -> bool {
        modifiers
            .iter()
            .any(|modifier| modifier.name.contains("egress volume"))
    }

    /// §4: at 4× the family p90 the volume modifier is present, at +10.
    #[test]
    fn scoring_volume_adds_the_modifier_at_four_times_the_p90() {
        let modifiers = volume_modifiers(4_000, Some(1_000));
        assert!(has_volume(&modifiers));
        let volume = modifiers
            .iter()
            .find(|modifier| modifier.name.contains("egress volume"))
            .expect("the volume modifier");
        assert_eq!(volume.delta, scoring::MOD_EGRESS_VOLUME_ANOMALY);
        assert_eq!(volume.delta, 10);
    }

    /// §4: at 1× the family p90 there is no volume modifier.
    #[test]
    fn scoring_volume_absent_at_one_times_the_p90() {
        assert!(!has_volume(&volume_modifiers(1_000, Some(1_000))));
    }

    /// No learned p90 means no modifier at all, even for a large upload.
    #[test]
    fn scoring_volume_absent_without_a_learned_p90() {
        assert!(!has_volume(&volume_modifiers(4_000, None)));
    }

    /// Never from a fixed byte count: 2 MB is no anomaly for a family that normally sends 1 MB.
    #[test]
    fn scoring_volume_is_relative_to_the_family_not_a_byte_count() {
        assert!(!has_volume(&volume_modifiers(2_000_000, Some(1_000_000))));
    }

    /// The p90 the modifier reads is the one learned before the row, never one that includes it.
    #[test]
    fn scoring_volume_reads_the_p90_before_the_row() {
        let mut detection = Detection::new();
        let learned: Vec<Value> = (0..10)
            .map(|i| as_yaml(&volume_egress(&format!("s{i}"), 1_000 + i, 1_000)))
            .collect();
        detection.feed(learned);
        detection.feed([as_yaml(&volume_egress("e4", 5_000, 4_000))]);
        assert_eq!(detection.egress_p90("e4"), Some(1_000));
        assert_eq!(
            detection.egress_p90("s0"),
            None,
            "nothing was learned before s0"
        );
    }

    fn net_event(kind: NetEventType) -> NetEvent {
        let none = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
        NetEvent {
            timestamp: Instant::now(),
            local_addr: none,
            remote_addr: none,
            pid: 0,
            sample_gap: kind == NetEventType::SampleGap,
            event_type: kind,
            bytes_out: 0,
            bytes_in: 0,
            duration_ms: 0,
        }
    }

    /// The overrun the sensor reports reaches `Status.gaps` and degrades the verdict: it is not
    /// dropped between the sensor and `status.get`.
    #[test]
    fn runtime_gap_a_sample_gap_reaches_the_status() {
        let (tx, rx) = mpsc::channel();
        let mut gaps = Vec::new();

        let store = verdict_store("net-gap");
        tx.send(net_event(NetEventType::SampleGap)).unwrap();
        drain_net(
            &rx,
            &store,
            &mut Vec::new(),
            None,
            &mut Session::default(),
            &mut gaps,
        )
        .unwrap();

        assert_eq!(gaps, vec!["net.sample_gap".to_string()]);
        let status = status_from(vec!["sensor-net".to_string()], false, &gaps, "", 0);
        assert_eq!(status.gaps, vec!["net.sample_gap".to_string()]);
        assert_eq!(status.verdict, "Coverage incomplete");
    }

    /// A sampled connection is not a gap: coverage stays clean.
    #[test]
    fn runtime_gap_a_connection_is_not_a_gap() {
        let (tx, rx) = mpsc::channel();
        let mut gaps = Vec::new();

        let store = verdict_store("net-created");
        tx.send(net_event(NetEventType::Created)).unwrap();
        drain_net(
            &rx,
            &store,
            &mut Vec::new(),
            None,
            &mut Session::default(),
            &mut gaps,
        )
        .unwrap();
        assert_eq!(
            store.read_all().unwrap().len(),
            0,
            "a creation is not a row: only the connection's close is"
        );

        assert!(gaps.is_empty(), "no overrun, no gap: {gaps:?}");
        assert_eq!(verdict(false, &gaps), "Watching, nothing suspicious");
    }

    /// T-203's gate: a read of a secret outside a session is dropped, and the same read while
    /// the session is open is one `file.read` with its class and `reader: session`.
    #[test]
    fn secret_read_a_read_outside_a_session_is_dropped() {
        let store = verdict_store("secret-gate");
        let (tx, rx) = mpsc::channel();
        let read = SecretReadEvent {
            path: PathBuf::from("/home/nobody/.aws/credentials"),
            class: sensors::CLASS_CLOUD,
            detected_at: Instant::now(),
        };
        let mut cold = Session::default();
        tx.send(read.clone()).unwrap();
        assert_eq!(
            drain_secret_reads(
                &rx,
                &store,
                &mut Vec::new(),
                None,
                &mut cold,
                Path::new("/home/nobody"),
                &Canaries::default()
            )
            .unwrap(),
            0,
            "no session, no row"
        );
        assert_eq!(store.read_all().unwrap().len(), 0);

        // An agent that outlived §6.7's dwell opens the session.
        let mut warm = Session::default();
        warm.note_agent(4242, Instant::now() - WARM_DWELL);
        tx.send(read).unwrap();
        let mut rows = Vec::new();
        assert_eq!(
            drain_secret_reads(
                &rx,
                &store,
                &mut rows,
                None,
                &mut warm,
                Path::new("/home/nobody"),
                &Canaries::default()
            )
            .unwrap(),
            1
        );
        assert_eq!(rows.len(), 1, "the row reaches the detector's buffer");
        let stored = store.read_all().unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].class.as_deref(), Some("secret.cloud"));
    }

    /// T-202: the row that reaches the detector carries §2's `dst_first_seen` — false while the
    /// table is inside its seven-day observation window, true for a host it has never held,
    /// false again for one it already has.
    #[test]
    fn first_seen_a_row_says_whether_its_destination_is_new() {
        const DAY: i64 = 86_400;
        let store = verdict_store("first-seen");
        store.destination_observation_start(DAY).unwrap();
        let mut early_host = net_event(NetEventType::Closed);
        early_host.remote_addr = "203.0.113.7:443".parse().unwrap();
        let early = egress_event(&early_host, &Session::default(), &store, 3 * DAY);
        assert_eq!(
            early.extras.get("dst_first_seen"),
            Some(&serde_json::json!(false)),
            "three days of observation cannot call anything new"
        );

        let mut new_host = net_event(NetEventType::Closed);
        new_host.remote_addr = "198.51.100.9:8443".parse().unwrap();
        let window = egress_event(&new_host, &Session::default(), &store, 8 * DAY);
        assert_eq!(
            window.extras.get("dst_first_seen"),
            Some(&serde_json::json!(true)),
            "a host the table has never held, past the window, is first-seen"
        );
        let again = egress_event(&new_host, &Session::default(), &store, 9 * DAY);
        assert_eq!(
            again.extras.get("dst_first_seen"),
            Some(&serde_json::json!(false)),
            "the row before it put the host in the table"
        );
        assert_eq!(
            again.extras.get("dst").and_then(|dst| dst.as_str()),
            Some("198.51.100.9:8443"),
            "the table is per host, and the row still names the endpoint"
        );
        assert!(
            !early.extras.contains_key("agent"),
            "the row keeps its extra out of the envelope"
        );
    }

    /// A store holding one incident at the score §4 calls critical/high.
    fn verdict_store(test: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("ah-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Store::open(dir.join("events.db")).unwrap()
    }

    fn record_incident(store: &Store, id: &str) {
        store
            .record_incident(&Incident {
                incident_id: id.to_string(),
                rule: "AI-REL-001".to_string(),
                tier: "D2".to_string(),
                severity: "critical".to_string(),
                score: 82,
                title: "Claude Code endpoint repointed to an unknown relay".to_string(),
                evidence: vec!["ev_1".to_string()],
                created_ts: "2026-12-05T00:00:00Z".to_string(),
                allowlisted: false,
                rules: Vec::new(),
            })
            .unwrap();
    }

    /// §2.1: an open critical says `Needs attention`, and a coverage gap does not hide it.
    #[test]
    fn status_verdict_an_open_critical_says_needs_attention() {
        let store = verdict_store("status-verdict-open");
        record_incident(&store, "inc-open");
        let state = ApiState::default();
        state.load_open(&store);
        let now = api::unix_now();
        let sensors = vec!["sensor-net".to_string()];

        let status = status_from(sensors.clone(), false, &[], "", state.open_count(now));
        assert_eq!(status.verdict, "Needs attention");

        // §8 caps a clean verdict at `Coverage incomplete`; an open incident outranks the cap.
        let gaps = vec!["net.sample_gap".to_string()];
        let gapped = status_from(sensors, false, &gaps, "", state.open_count(now));
        assert_eq!(gapped.verdict, "Needs attention");
        assert_eq!(gapped.gaps, gaps);

        // The run loop's own update path: a firing recorded mid-run counts without a re-read, and
        // an acknowledgement stops it counting at once (`incident.ack`).
        state
            .open_incidents()
            .record("inc-new", 82, Triage::default());
        assert_eq!(state.open_count(now), 2);
        state.open_incidents().acknowledge("inc-new");
        assert_eq!(state.open_count(now), 1);
    }

    /// §2.1: acknowledged means the user dealt with it, so the clean verdict comes back.
    #[test]
    fn status_verdict_an_acknowledged_incident_leaves_the_clean_verdict() {
        let store = verdict_store("status-verdict-ack");
        record_incident(&store, "inc-ack");
        store.acknowledge("inc-ack").unwrap();
        let state = ApiState::default();
        state.load_open(&store);

        let status = status_from(
            vec!["sensor-net".to_string()],
            false,
            &[],
            "",
            state.open_count(api::unix_now()),
        );
        assert_eq!(status.verdict, "Watching, nothing suspicious");
    }

    /// §2.1/§4: a snooze is a window, not a deletion — it silences the verdict until it ends.
    #[test]
    fn status_verdict_a_snoozed_incident_leaves_the_clean_verdict() {
        let store = verdict_store("status-verdict-snooze");
        record_incident(&store, "inc-snooze");
        store.snooze("inc-snooze", api::unix_now() + 3_600).unwrap();
        let state = ApiState::default();
        state.load_open(&store);
        let now = api::unix_now();
        let sensors = vec!["sensor-net".to_string()];

        let status = status_from(sensors.clone(), false, &[], "", state.open_count(now));
        assert_eq!(status.verdict, "Watching, nothing suspicious");

        // The same set, asked about a later clock: the window ended, so it counts again.
        let later = status_from(sensors, false, &[], "", state.open_count(now + 3_600));
        assert_eq!(later.verdict, "Needs attention");
    }
}

#[cfg(test)]
mod package_tests {
    use super::*;

    fn exec(pid: u32, ppid: u32, comm: &str) -> ProcessEvent {
        ProcessEvent {
            pid,
            ppid,
            comm: comm.to_string(),
            state: sensors::ProcessState::Running,
            event_type: ProcessEventType::Exec,
            timestamp: Instant::now(),
            start_time: 1,
        }
    }

    /// T-207: what a `pkg.install` is. A manager's install subcommand is one; a build, or any
    /// other binary that happens to carry the word, is not.
    #[test]
    fn install_a_manager_install_is_one_and_a_build_is_not() {
        // What the kernel reports for a `#!/bin/bash` npm: the interpreter first, the script
        // second, and the tool's name only in `comm`.
        let install: Vec<String> = ["/bin/bash", "/opt/npm", "install", "leftpad"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            install_from_exec(&exec(10, 9, "npm"), &install),
            Some(Install {
                manager: "npm".to_string(),
                name: "leftpad".to_string()
            })
        );
        let direct: Vec<String> = ["/usr/bin/npm", "install", "leftpad"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            install_from_exec(&exec(10, 9, "npm"), &direct),
            Some(Install {
                manager: "npm".to_string(),
                name: "leftpad".to_string()
            })
        );

        let build: Vec<String> = ["cargo", "build"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            install_from_exec(&exec(11, 9, "cargo"), &build),
            None,
            "a build is not an install"
        );

        let other: Vec<String> = ["node", "install"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            install_from_exec(&exec(12, 9, "node"), &other),
            None,
            "only the known managers are installs"
        );
    }

    /// T-207: the tree. A descendant of the manager belongs to its install; a stranger's line
    /// belongs to none, and only a lifecycle script is a `pkg.script`.
    #[test]
    fn install_the_tree_is_the_manager_and_its_descendants() {
        let mut session = Session::default();
        session.note_parent(21, 20);
        session.note_install(
            20,
            Install {
                manager: "npm".to_string(),
                name: "leftpad".to_string(),
            },
        );

        assert_eq!(
            session
                .install_of(21)
                .map(|(root, install)| (root, install.manager)),
            Some((20, "npm".to_string())),
            "the postinstall's line is the install's tree"
        );
        assert_eq!(
            session.install_of(99),
            None,
            "a stranger belongs to no install"
        );

        let postinstall: Vec<String> = ["/bin/bash", "/tmp/pkg/postinstall.sh"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(
            lifecycle_hook(&postinstall),
            Some("postinstall".to_string())
        );
        let plain: Vec<String> = ["/bin/bash", "/tmp/pkg/build.sh"]
            .iter()
            .map(|arg| arg.to_string())
            .collect();
        assert_eq!(lifecycle_hook(&plain), None);
    }

    /// T-190: `storage.retention.*` names the four classes of ARCHITECTURE §8's table; anything
    /// else — another key, or a window that is not a number of days — is left alone.
    #[test]
    fn retention_windows_read_the_storage_keys() {
        let configured = BTreeMap::from([
            ("incident".to_string(), "120d".to_string()),
            ("d1d2".to_string(), "45".to_string()),
            ("raw_file_read".to_string(), "2 days".to_string()),
            ("agent.transcript".to_string(), "30d".to_string()),
            ("d3d4".to_string(), "soon".to_string()),
        ]);
        let windows = retention_windows(&configured);
        assert_eq!(windows.get("incident"), Some(&120));
        assert_eq!(windows.get("d1d2"), Some(&45));
        assert_eq!(windows.get("raw_file_read"), Some(&2));
        assert_eq!(
            windows.get("d3d4"),
            None,
            "a window that is not a number of days is ignored"
        );
        assert_eq!(windows.len(), 3, "a key with no class behind it is ignored");
    }
}

#[cfg(test)]
mod process_silent_tests {
    use super::*;

    /// T-268: `process.silent` is named only for a warm session of 10 s with no process event,
    /// and it clears on the first event or when the session cools.
    #[test]
    fn process_silent_gap_follows_a_warm_silent_session() {
        let base = Instant::now();
        let mut gaps = Vec::new();
        update_process_silent(&mut gaps, Some(base), 0, base + Duration::from_secs(9));
        assert!(gaps.is_empty(), "not yet 10 s: {gaps:?}");
        update_process_silent(&mut gaps, Some(base), 0, base + PROCESS_SILENT_AFTER);
        assert_eq!(gaps, vec![PROCESS_SILENT_GAP.to_string()]);
        update_process_silent(&mut gaps, Some(base), 0, base + Duration::from_secs(12));
        assert_eq!(gaps.len(), 1, "named once, not per tick");
        update_process_silent(&mut gaps, Some(base), 3, base + Duration::from_secs(12));
        assert!(gaps.is_empty(), "an event clears it: {gaps:?}");
        update_process_silent(&mut gaps, Some(base), 0, base + Duration::from_secs(12));
        update_process_silent(&mut gaps, None, 0, base + Duration::from_secs(12));
        assert!(gaps.is_empty(), "a cold session clears it: {gaps:?}");
    }
}

#[cfg(test)]
mod session_roots_tests {
    use super::*;

    fn open(session: &mut Session, pid: u32, ppid: u32, family: &str) {
        session.note_parent(pid, ppid);
        session.note_family(pid, family.to_string());
        session.note_agent(pid, Instant::now());
    }

    /// T-282: an Electron app is one session: its zygote, gpu and utility processes carry the
    /// app's comm but are the root's children.
    #[test]
    fn session_roots_a_freebuff_root_with_electron_children_is_one_session() {
        let mut session = Session::default();
        open(&mut session, 100, 1, "freebuff");
        open(&mut session, 101, 100, "freebuff"); // --type=zygote
        open(&mut session, 102, 100, "freebuff"); // --type=gpu-process
        open(&mut session, 103, 100, "freebuff"); // --type=utility
        open(&mut session, 104, 101, "freebuff"); // a renderer under the zygote
        let rows = session.live_agents();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            (rows[0].0, rows[0].1.as_str(), rows[0].3),
            (100, "freebuff", 4)
        );
    }

    #[test]
    fn session_roots_two_independent_claude_processes_are_two_roots() {
        let mut session = Session::default();
        open(&mut session, 200, 1187, "claude-code");
        open(&mut session, 300, 1187, "claude-code");
        let rows = session.live_agents();
        let pids: Vec<u32> = rows.iter().map(|row| row.0).collect();
        assert_eq!(pids, vec![200, 300]);
        assert!(rows.iter().all(|row| row.3 == 0));
    }

    /// An agent of another family under a root is its own session, not a folded child.
    #[test]
    fn session_roots_a_different_family_below_a_root_stays_a_root() {
        let mut session = Session::default();
        open(&mut session, 10, 1, "claude-code");
        open(&mut session, 11, 10, "codex");
        assert_eq!(session.live_agents().len(), 2);
    }
}
