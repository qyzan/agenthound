use std::collections::{HashMap, HashSet};
use std::fs;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::proc_connector::{ProcConnector, ProcEventKind, ProcNotification};

/// Process sampling period while a session is warm (`ARCHITECTURE.md` §6.4: 1 s).
pub const SAMPLE_INTERVAL: Duration = Duration::from_millis(1000);

/// Process sampling period while a warm session's agent is quiet (`ARCHITECTURE.md` §6.4: 2 s).
pub const QUIET_INTERVAL: Duration = Duration::from_secs(2);

/// IDLE poll period when the proc connector is unavailable. §6.4 wants event-driven sampling
/// while no session is open, and the connector gives exactly that; unprivileged (EPERM) the
/// fallback still has to notice an agent starting, so it polls slowly enough to fit §6.9's
/// 0.2 wakeups/s budget (5 s = 0.2/s, see T-183).
pub const IDLE_INTERVAL: Duration = Duration::from_secs(5);

/// A process event from the sensor-process module.
#[derive(Clone, Debug)]
pub struct ProcessEvent {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: ProcessState,
    pub event_type: ProcessEventType,
    pub timestamp: Instant,
    /// Start time in clock ticks since boot, the pid-reuse discriminator (T-186): a fork's
    /// `Created` and the `Exec` that follows it share it, and a reused pid does not.
    pub start_time: u64,
}

/// Process state enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Sleeping,
    DiskSleep,
    Stopped,
    Zombie,
    Dead,
}

/// Process event type enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProcessEventType {
    Created,
    Exec,
    Exited,
    Signaled,
    Loaded, // loaded from procfs
}

/// Debounce state for a single pid.
#[derive(Debug)]
pub struct PidDebounce {
    last_reported: Instant,
    interval_ms: u64,
}

impl PidDebounce {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            last_reported: Instant::now() - Duration::from_millis(interval_ms),
            interval_ms,
        }
    }

    pub fn should_report(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_reported).as_millis() as u64;
        if elapsed >= self.interval_ms {
            self.last_reported = now;
            true
        } else {
            false
        }
    }
}

/// What one `/proc/<pid>` read (or one netlink notification) says about a process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: ProcessState,
    /// Start time in clock ticks since boot; the pid-reuse discriminator.
    pub start_time: u64,
}

/// The lineage the sensor keeps for one pid.
///
/// It is dropped and rebuilt whenever the image changes (exec, or a reused pid), so a stale
/// parent chain can never be attributed to the process that replaced it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Lineage {
    ppid: u32,
    comm: String,
    start_time: u64,
}

#[derive(Default)]
struct Tracker {
    lineage: HashMap<u32, Lineage>,
    /// The first observation is the baseline: everything already running is known, not news.
    seeded: bool,
}

/// A sensor that polls procfs and reads proc-connector notifications for process events.
pub struct SensorProcess {
    /// Channel to send events through.
    tx: mpsc::Sender<ProcessEvent>,
    /// Running flag.
    running: Arc<AtomicBool>,
    /// Lineage cache, shared with the polling thread.
    tracker: Arc<Mutex<Tracker>>,
    /// Whether a session is open: the loop polls at §6.4's 1 s then, and slowly while IDLE.
    warm: Arc<AtomicBool>,
    /// Set by the daemon while a warm session is quiet (§6.4): the poll then runs at 2 s.
    quiet: Arc<AtomicBool>,
    /// Told whenever events are sent, so the daemon's loop can sleep until one arrives (T-183b).
    notify: Option<mpsc::Sender<()>>,
    /// T-204: with `CAP_NET_ADMIN` the connector is the source, so the loop drains it and does
    /// not walk `/proc` at all. Without the capability the poll is the source, as before.
    connector_source: bool,
}

impl SensorProcess {
    /// Create a new sensor-process. It is idle until `start`.
    pub fn new(tx: mpsc::Sender<ProcessEvent>) -> Self {
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            tracker: Arc::new(Mutex::new(Tracker::default())),
            warm: Arc::new(AtomicBool::new(false)),
            quiet: Arc::new(AtomicBool::new(false)),
            notify: None,
            connector_source: false,
        }
    }

    /// Whether the polling loop is running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Wake the daemon's loop when this sensor sends events (T-183b).
    pub fn set_notify(&mut self, notify: mpsc::Sender<()>) {
        self.notify = Some(notify);
    }

    /// Tell the loop whether a session is open (§6.4: 1 s while WARM, a slow IDLE poll otherwise).
    pub fn set_warm(&self, warm: bool) {
        self.warm.store(warm, Ordering::SeqCst);
    }

    /// Tell the loop whether the warm session is quiet (§6.4 WARM-quiet: 2 s instead of 1 s).
    pub fn set_quiet(&self, quiet: bool) {
        self.quiet.store(quiet, Ordering::SeqCst);
    }

    /// Choose the connector as the source (T-204). If the kernel still refuses the socket, the
    /// loop falls back to the poll rather than reporting no process events at all.
    pub fn set_connector_source(&mut self, connector_source: bool) {
        self.connector_source = connector_source;
    }

    /// Whether the loop is in its warm (1 s) mode.
    pub fn is_warm(&self) -> bool {
        self.warm.load(Ordering::SeqCst)
    }

    /// Start the polling loop. A second call does not start a second loop.
    pub fn start(&mut self) {
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let running = self.running.clone();
        let tracker = self.tracker.clone();
        let tx = self.tx.clone();
        let warm = self.warm.clone();
        let quiet = self.quiet.clone();
        let notify = self.notify.clone();
        let connector_source = self.connector_source;
        // T-268: the poll seeds its lineage here, on the caller's thread, before `start` returns.
        // A caller that reads the running processes next (the daemon's baseline) then sees a
        // table that is either in the seed (baseline) or appears after it (an exec), never a
        // process that falls between the two.
        if !connector_source {
            observe(&self.tracker, &self.tx, &read_proc_table());
        }

        thread::spawn(move || {
            // T-268: the connector is opened only when the probe chose it. Inside a user
            // namespace it binds and then reports pids from the initial namespace, so a poll-
            // chosen run must never drain it.
            let mut connector = if connector_source {
                ProcConnector::open().ok()
            } else {
                None
            };
            // T-204: a probe that said `CAP_NET_ADMIN` but a kernel that still refuses the
            // socket must not leave the run blind, so the poll stays as the fallback.
            let poll = poll_is_the_source(connector_source, connector.is_some());

            while running.load(Ordering::SeqCst) {
                if let Some(connector) = connector.as_mut() {
                    for notification in connector.drain() {
                        apply_notification(&tracker, &tx, notification);
                    }
                }
                let events = if poll {
                    observe(&tracker, &tx, &read_proc_table())
                } else {
                    Vec::new()
                };
                if !events.is_empty()
                    && let Some(notify) = notify.as_ref()
                {
                    let _ = notify.send(());
                }
                thread::sleep(if warm.load(Ordering::SeqCst) {
                    if quiet.load(Ordering::SeqCst) {
                        QUIET_INTERVAL
                    } else {
                        SAMPLE_INTERVAL
                    }
                } else {
                    IDLE_INTERVAL
                });
            }
        });
    }

    /// Stop the polling loop.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Read procfs once and emit an event for every process that appeared, changed image or
    /// exited. The first call seeds the lineage and reports nothing.
    pub fn poll_once(&self) -> Vec<ProcessEvent> {
        observe(&self.tracker, &self.tx, &read_proc_table())
    }

    /// Diff an explicit snapshot against the lineage. This is what `poll_once` runs on the
    /// procfs table, split out so a caller (or a test) can feed its own.
    pub fn observe(&self, snapshot: &[ProcInfo]) -> Vec<ProcessEvent> {
        observe(&self.tracker, &self.tx, snapshot)
    }

    /// The comm the sensor currently attributes to `pid`, if it is tracked.
    pub fn lineage_comm(&self, pid: u32) -> Option<String> {
        self.tracker
            .lock()
            .ok()
            .and_then(|tracker| tracker.lineage.get(&pid).map(|line| line.comm.clone()))
    }

    /// How many pids the lineage currently holds.
    pub fn lineage_len(&self) -> usize {
        self.tracker
            .lock()
            .map(|tracker| tracker.lineage.len())
            .unwrap_or(0)
    }
}

fn observe(
    tracker: &Mutex<Tracker>,
    tx: &mpsc::Sender<ProcessEvent>,
    snapshot: &[ProcInfo],
) -> Vec<ProcessEvent> {
    let mut events = Vec::new();
    let Ok(mut tracker) = tracker.lock() else {
        return events;
    };

    if !tracker.seeded {
        for info in snapshot {
            tracker.lineage.insert(info.pid, lineage_of(info));
        }
        tracker.seeded = true;
        return events;
    }

    let mut present = HashSet::with_capacity(snapshot.len());
    for info in snapshot {
        present.insert(info.pid);
        match tracker.lineage.get(&info.pid) {
            None => {
                tracker.lineage.insert(info.pid, lineage_of(info));
                events.push(event_of(info, ProcessEventType::Created));
            }
            Some(known) if known.start_time != info.start_time => {
                // The pid was reused: the old process is gone and a new one owns the number.
                events.push(exited_event(&info.pid, known));
                tracker.lineage.insert(info.pid, lineage_of(info));
                events.push(event_of(info, ProcessEventType::Created));
            }
            Some(known) if known.comm != info.comm || known.ppid != info.ppid => {
                // Same pid, same start time, different image: an exec replaced the process,
                // so the cached lineage is invalidated and rebuilt for the new image.
                tracker.lineage.remove(&info.pid);
                tracker.lineage.insert(info.pid, lineage_of(info));
                events.push(event_of(info, ProcessEventType::Exec));
            }
            Some(_) => {}
        }
    }

    let gone: Vec<u32> = tracker
        .lineage
        .keys()
        .filter(|pid| !present.contains(pid))
        .copied()
        .collect();
    for pid in gone {
        if let Some(known) = tracker.lineage.remove(&pid) {
            events.push(exited_event(&pid, &known));
        }
    }

    for event in &events {
        let _ = tx.send(event.clone());
    }
    events
}

/// Turn one proc-connector notification into an event, keeping the lineage in step.
fn apply_notification(
    tracker: &Mutex<Tracker>,
    tx: &mpsc::Sender<ProcessEvent>,
    notification: ProcNotification,
) {
    match notification.kind {
        ProcEventKind::Exit => {
            let Ok(mut tracker) = tracker.lock() else {
                return;
            };
            if let Some(known) = tracker.lineage.remove(&notification.pid) {
                let _ = tx.send(exited_event(&notification.pid, &known));
            }
        }
        ProcEventKind::Fork => {
            // Register the child and report it immediately. This must not run a snapshot
            // diff: a one-element snapshot would look like every other process had exited.
            let Some(info) = read_proc_info(notification.pid) else {
                return;
            };
            let Ok(mut tracker) = tracker.lock() else {
                return;
            };
            let is_new = tracker
                .lineage
                .insert(info.pid, lineage_of(&info))
                .is_none();
            if is_new && tracker.seeded {
                let _ = tx.send(event_of(&info, ProcessEventType::Created));
            }
        }
        ProcEventKind::Exec => {
            let Some(info) = read_proc_info(notification.pid) else {
                return;
            };
            let Ok(mut tracker) = tracker.lock() else {
                return;
            };
            if tracker.lineage.remove(&info.pid).is_some() {
                tracker.lineage.insert(info.pid, lineage_of(&info));
                let _ = tx.send(event_of(&info, ProcessEventType::Exec));
            }
        }
    }
}

fn lineage_of(info: &ProcInfo) -> Lineage {
    Lineage {
        ppid: info.ppid,
        comm: info.comm.clone(),
        start_time: info.start_time,
    }
}

fn event_of(info: &ProcInfo, event_type: ProcessEventType) -> ProcessEvent {
    ProcessEvent {
        pid: info.pid,
        ppid: info.ppid,
        comm: info.comm.clone(),
        state: info.state.clone(),
        event_type,
        timestamp: Instant::now(),
        start_time: info.start_time,
    }
}

fn exited_event(pid: &u32, known: &Lineage) -> ProcessEvent {
    ProcessEvent {
        pid: *pid,
        ppid: known.ppid,
        comm: known.comm.clone(),
        state: ProcessState::Dead,
        event_type: ProcessEventType::Exited,
        timestamp: Instant::now(),
        start_time: known.start_time,
    }
}

/// Read every process in `/proc`.
pub fn read_proc_table() -> Vec<ProcInfo> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter_map(read_proc_info)
        .collect()
}

/// Read `/proc/<pid>/stat` for one process.
///
/// `comm` sits in parentheses and may contain spaces and parentheses, so the fields after it
/// are taken from the last `)`.
pub fn read_proc_info(pid: u32) -> Option<ProcInfo> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let comm = stat[open + 1..close].to_string();
    let fields: Vec<&str> = stat[close + 1..].split_whitespace().collect();
    // fields[0] is state, [1] ppid, … [19] starttime (field 22 of the stat line).
    let state = match fields.first()?.chars().next()? {
        'R' => ProcessState::Running,
        'S' => ProcessState::Sleeping,
        'D' => ProcessState::DiskSleep,
        'T' | 't' => ProcessState::Stopped,
        'Z' => ProcessState::Zombie,
        'X' | 'x' => ProcessState::Dead,
        _ => ProcessState::Sleeping,
    };
    Some(ProcInfo {
        pid,
        ppid: fields.get(1)?.parse().ok()?,
        comm,
        state,
        start_time: fields.get(19)?.parse().ok()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_process_event_creation() {
        let (tx, _rx) = mpsc::channel::<ProcessEvent>();
        let mut sensor = SensorProcess::new(tx);
        assert!(!sensor.is_running());
        sensor.start();
        assert!(sensor.is_running());
        std::thread::sleep(Duration::from_millis(200));
        sensor.stop();
        assert!(!sensor.is_running());
    }

    #[test]
    fn test_process_event_fields() {
        let event = ProcessEvent {
            pid: 1,
            ppid: 0,
            comm: "test".to_string(),
            state: ProcessState::Running,
            event_type: ProcessEventType::Loaded,
            timestamp: Instant::now(),
            start_time: 0,
        };
        assert!(event.pid > 0);
        assert!(!event.comm.is_empty());
    }

    #[test]
    fn test_pid_debounce() {
        let mut debounce = PidDebounce::new(200);
        assert!(debounce.should_report());
        std::thread::sleep(Duration::from_millis(50));
        assert!(!debounce.should_report());
        std::thread::sleep(Duration::from_millis(150));
        assert!(debounce.should_report());
    }

    #[test]
    fn netlink_fork_keeps_the_rest_of_the_lineage() {
        let (tx, rx) = mpsc::channel::<ProcessEvent>();
        let sensor = SensorProcess::new(tx);
        let a = ProcInfo {
            pid: 111,
            ppid: 1,
            comm: "a".to_string(),
            state: ProcessState::Sleeping,
            start_time: 1,
        };
        let b = ProcInfo {
            pid: 222,
            ..a.clone()
        };
        assert!(sensor.observe(&[a, b]).is_empty(), "baseline only");

        // A fork notification for a real process the lineage has not seen yet.
        let me = std::process::id();
        apply_notification(
            &sensor.tracker,
            &sensor.tx,
            crate::proc_connector::ProcNotification {
                kind: crate::proc_connector::ProcEventKind::Fork,
                pid: me,
                ppid: 1,
            },
        );

        let events: Vec<ProcessEvent> = rx.try_iter().collect();
        assert_eq!(events.len(), 1, "one Created for the new pid: {events:?}");
        assert_eq!(events[0].pid, me);
        assert_eq!(events[0].event_type, ProcessEventType::Created);
        assert_eq!(
            sensor.lineage_len(),
            3,
            "a one-pid notification must not look like every other process exited"
        );
    }

    #[test]
    fn process_info_is_read_from_procfs() {
        let info = read_proc_info(std::process::id()).expect("our own /proc entry");
        assert_eq!(info.pid, std::process::id());
        assert!(!info.comm.is_empty());
        assert!(info.start_time > 0);
    }
}

/// T-268: whether the loop polls procfs. The poll is the source unless the probe chose the
/// connector and the kernel gave the socket.
fn poll_is_the_source(connector_source: bool, connector_opened: bool) -> bool {
    !connector_source || !connector_opened
}

#[cfg(test)]
mod source_plan_tests {
    use super::*;

    /// T-268: `start` returns with the poll already seeded, so a process running now is in the
    /// lineage before the caller's next read.
    #[test]
    fn process_poll_is_seeded_before_start_returns() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = SensorProcess::new(tx);
        sensor.set_connector_source(false);
        assert_eq!(sensor.lineage_len(), 0);
        sensor.start();
        assert!(
            sensor.lineage_len() > 0,
            "the seed ran before start returned"
        );
        sensor.stop();
    }

    #[test]
    fn process_source_plan_poll_when_the_probe_chose_the_poll() {
        // The probe chose the poll: the connector is never opened, so the poll is the source
        // whether or not a socket could have been opened.
        assert!(poll_is_the_source(false, false));
        assert!(poll_is_the_source(false, true));
    }

    #[test]
    fn process_source_plan_connector_only_when_chosen_and_opened() {
        assert!(!poll_is_the_source(true, true));
        // The probe chose the connector but the kernel refused it: the poll keeps the run seeing.
        assert!(poll_is_the_source(true, false));
    }
}
