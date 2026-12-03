//! `agenthoundd` — the background monitor.
//!
//! Skeleton only: no sensor, correlator, or IPC socket is wired yet. The delivery
//! loop below is real and runs from `alerts.digest`; the sensor and `status.get`
//! socket arrive with T-005.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use agenthound_core::settings::{Document, Settings, Sink, config_path};
use alert::{
    AlertEnvelope, AlertSink, BoundedSpool, DeliveryLoop, DeliveryStatus, FileSink, SpoolConfig,
};

/// 32 MB spool cap (docs/alerting.md §8).
const SPOOL_MAX_BYTES: u64 = 32 * 1024 * 1024;

/// 1 s, 5 s, 30 s, 2 min, 10 min, then park (§8).
const RETRY_LADDER_MONO: [u64; 5] = [1_000, 5_000, 30_000, 120_000, 600_000];

/// The file sink the loop writes to.
struct FileAlertSink {
    file: FileSink,
}

impl AlertSink for FileAlertSink {
    fn deliver(&mut self, envelope: &AlertEnvelope) -> Result<(), DeliveryStatus> {
        // A local write failure is worth retrying; a bad path surfaces once the
        // ladder parks it.
        self.file
            .write_alert(envelope)
            .map_err(|_| DeliveryStatus::Retryable)
    }
}

fn main() {
    let settings = load_settings();
    // The IPC socket is the readiness signal: it exists exactly while the daemon runs and is
    // able to serve. `status.get` and the accept loop arrive with T-005.
    let _ipc = bind_ipc_socket();
    let path = alert_log_path(&settings);
    let file = match FileSink::new(&path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("agenthoundd: cannot open {}: {error}", path.display());
            return;
        }
    };

    let spool = BoundedSpool::new(SpoolConfig {
        max_total_bytes: SPOOL_MAX_BYTES,
        retry_ladder: RETRY_LADDER_MONO.to_vec(),
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    });
    // The manager carries the configured `alerts.digest` ("4h", `None` = send
    // immediately); nothing here reads a hard-coded window.
    let mut delivery = DeliveryLoop::new(
        settings.alerts.delivery_manager(spool),
        FileAlertSink { file },
    );

    // Skeleton lifetime: the sensor and IPC run loop arrive with T-005, so today
    // the daemon drives deliver-then-flush for a bounded while and exits.
    let started = Instant::now();
    let until = started + run_lifetime();
    while Instant::now() < until {
        // Quiet hours need a local wall clock; it is not wired yet, so `None`
        // leaves that check off (digest batching does not depend on it).
        let report = delivery.tick(started.elapsed().as_millis() as u64, None);
        if report.delivered > 0 || report.failed > 0 {
            eprintln!(
                "agenthoundd: delivered {} alert(s), {} failed",
                report.delivered, report.failed
            );
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// How long the skeleton stays up. `AGENTHOUNDD_RUN_MS` lets a test measure a live process;
/// the real run loop replaces this with T-005.
fn run_lifetime() -> Duration {
    std::env::var("AGENTHOUNDD_RUN_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .map(Duration::from_millis)
        .unwrap_or(Duration::from_secs(2))
}

/// Bind the IPC socket if a path is available. A failure is reported but not fatal: the
/// delivery loop is what this skeleton is for, and T-005 owns the real socket lifecycle.
fn bind_ipc_socket() -> Option<agenthound_core::IpcServer> {
    let path = std::env::var_os("AGENTHOUNDD_SOCKET")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path);

    match agenthound_core::IpcServer::bind(&path) {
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

/// Effective settings, or defaults when the config is missing or invalid.
fn load_settings() -> Settings {
    config_path()
        .ok()
        .and_then(|path| Document::load(&path).ok())
        .and_then(|document| document.effective().ok())
        .unwrap_or_default()
}

/// The `alerts.sinks` file sink, else the default local alert log.
fn alert_log_path(settings: &Settings) -> PathBuf {
    if let Some(path) = settings.alerts.sinks.iter().find_map(|sink| match sink {
        Sink::File { path, .. } => Some(path.clone()),
        _ => None,
    }) {
        return PathBuf::from(path);
    }

    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local").join("share"))
        })
        .unwrap_or_else(std::env::temp_dir);
    base.join("agenthound").join("alerts.jsonl")
}
