use std::collections::{HashMap, HashSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::sock_diag;

/// The sampling period of `sensor-net` (backlog T-022): one `/proc` socket snapshot per tick.
pub const SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

/// The sampling period while a warm session's agent is quiet (`ARCHITECTURE.md` §6.4: 2 s).
pub const QUIET_INTERVAL: Duration = Duration::from_secs(2);

/// A network event from the sensor-net module.
#[derive(Clone, Debug)]
pub struct NetEvent {
    pub timestamp: Instant,
    /// Local socket address (ip:port), sni is always null
    pub local_addr: SocketAddr,
    /// Remote socket address (ip:port), sni is always null
    pub remote_addr: SocketAddr,
    /// Associated pid from the pid map
    pub pid: u32,
    /// Event type
    pub event_type: NetEventType,
    /// Whether this event indicates a sampling gap
    pub sample_gap: bool,
    /// Bytes this side sent, from the socket's own kernel counters (T-201). Zero on
    /// `Created`: the counters are reported once, with the row that closes the connection.
    pub bytes_out: u64,
    /// Bytes this side received (T-201). Zero on `Created`.
    pub bytes_in: u64,
    /// How long the sampler saw the socket open, in milliseconds (T-201). Zero on `Created`.
    pub duration_ms: u64,
}

/// A socket the sampler has seen and not yet reported as gone, with the last counters it read
/// (T-201). The close row carries these: a connection's counters are cumulative, so the last
/// sighting before the kernel drops the socket holds its final numbers.
#[derive(Clone, Debug)]
struct LiveSocket {
    local: SocketAddr,
    remote: SocketAddr,
    pid: u32,
    first_seen: Instant,
    bytes_out: u64,
    bytes_in: u64,
}

/// Net event type enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetEventType {
    Created,
    Closed,
    SampleGap, // emitted when a tick overruns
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

/// One established socket as `/proc/net/tcp` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocketRow {
    pub local: SocketAddr,
    pub remote: SocketAddr,
    /// Kernel socket inode, the key that joins the socket table to a pid's fds.
    pub inode: u64,
}

/// A sensor that monitors network sockets with inode-to-pid mapping.
///
/// Sampling covers only the pids the caller put in the session set (lineage comes from
/// `sensor-process`), so a tick walks `/proc/<pid>/fd` for those pids and never the whole
/// process table. A tick that overruns the sampling period reports `net.sample_gap` instead
/// of pretending the window was covered.
#[derive(Clone)]
pub struct SensorNet {
    /// Channel to send events through.
    tx: mpsc::Sender<NetEvent>,
    /// Running flag: set by `start`, cleared by `stop`.
    running: Arc<AtomicBool>,
    /// Pids whose sockets are sampled (the session's set).
    session_pids: Arc<Mutex<Vec<u32>>>,
    /// Sockets seen and not yet closed, so one connection yields one `Created` and one
    /// `Closed`, and the close carries the last counters read (T-201).
    live: Arc<Mutex<HashMap<u64, LiveSocket>>>,
    /// Sampling period; a tick that takes longer than this is a gap.
    interval: Duration,
    /// Set by the daemon while the session is quiet (§6.4 WARM-quiet): the period is 2 s.
    quiet: Arc<AtomicBool>,
    /// Wakes the loop when the session set changes or `stop` is called, so a sensor with nothing to
    /// sample parks instead of ticking (T-183).
    wake_tx: Arc<Mutex<mpsc::Sender<()>>>,
    wake_rx: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl SensorNet {
    /// Create a new sensor-net. It is idle until `start`.
    pub fn new(tx: mpsc::Sender<NetEvent>) -> Self {
        let (wake_tx, wake_rx) = mpsc::channel();
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            session_pids: Arc::new(Mutex::new(Vec::new())),
            live: Arc::new(Mutex::new(HashMap::new())),
            interval: SAMPLE_INTERVAL,
            quiet: Arc::new(AtomicBool::new(false)),
            wake_tx: Arc::new(Mutex::new(wake_tx)),
            wake_rx: Arc::new(Mutex::new(wake_rx)),
        }
    }

    /// Whether the sampling loop is running.
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Replace the session's pid set. Only sockets owned by these pids are ever reported.
    ///
    /// An empty set is the episode closing: sockets the sampler still has open are reported as
    /// closed then, with the counters from their last sighting, rather than being dropped
    /// because the session ended first (T-201).
    pub fn set_session_pids(&self, pids: Vec<u32>) {
        if pids.is_empty() {
            self.close_live();
        }
        if let Ok(mut current) = self.session_pids.lock() {
            *current = pids;
        }
        self.wake();
    }

    /// Report every socket the sampler still holds as closed, and forget them.
    fn close_live(&self) -> usize {
        let live = {
            let Ok(mut live) = self.live.lock() else {
                return 0;
            };
            std::mem::take(&mut *live)
        };
        let now = Instant::now();
        let mut emitted = 0;
        for socket in live.into_values() {
            if self.tx.send(closed_event(&socket, now)).is_ok() {
                emitted += 1;
            }
        }
        emitted
    }

    /// Switch between the WARM period and the quiet 2 s period. A change wakes the loop, so the
    /// return to 250 ms does not wait out a 2 s sleep.
    pub fn set_quiet(&self, quiet: bool) {
        let was = self.quiet.swap(quiet, Ordering::SeqCst);
        if was != quiet {
            self.wake();
        }
    }

    /// The period the loop sleeps between samples right now.
    fn period(&self) -> Duration {
        if self.quiet.load(Ordering::SeqCst) {
            QUIET_INTERVAL
        } else {
            self.interval
        }
    }

    /// Nudge the sampling loop: a session opened, closed, or `stop` was called.
    fn wake(&self) {
        if let Ok(wake) = self.wake_tx.lock() {
            let _ = wake.send(());
        }
    }

    /// The pids currently sampled.
    pub fn session_pids(&self) -> Vec<u32> {
        self.session_pids
            .lock()
            .map(|pids| pids.clone())
            .unwrap_or_default()
    }

    /// Start the sampling loop. Calling it twice leaves one loop running.
    pub fn start(&self) {
        // `swap` makes the transition to running atomic, so a second caller cannot start a
        // second loop that would double every sample.
        if self.running.swap(true, Ordering::SeqCst) {
            return;
        }
        let this = self.clone();
        thread::spawn(move || this.run());
    }

    /// Stop the sampling loop.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
        self.wake();
    }

    /// The loop body: sample while a session is open, report an overrunning tick, sleep out the
    /// rest of the period. With no session there is nothing to attribute (§6.4), so the sensor
    /// parks on its wake channel rather than ticking 4×/s for an empty pid set (T-183).
    fn run(&self) {
        loop {
            if !self.is_running() {
                break;
            }
            if self.session_pids().is_empty() {
                let woken = match self.wake_rx.lock() {
                    Ok(wake) => wake.recv().is_ok(),
                    Err(_) => false,
                };
                if !woken {
                    break;
                }
                continue;
            }
            let tick = Instant::now();
            self.sample_once();
            self.emit_gap_if_overrun(tick.elapsed());
            // Sleep on the wake channel, so a change of period (or of the pid set) takes effect
            // at once; queued nudges are drained so they never accumulate.
            if let Ok(wake) = self.wake_rx.lock() {
                let _ = wake.recv_timeout(self.period());
                while wake.try_recv().is_ok() {}
            }
        }
    }

    /// Take one snapshot of the session's sockets: a `Created` for each socket not reported
    /// before, the current counters for one already open, and a `Closed` — with the counters
    /// from its last sighting — for one that left the table. Returns the number of events sent.
    pub fn sample_once(&self) -> usize {
        let pids = self.session_pids();
        if pids.is_empty() {
            return 0;
        }

        let pid_by_inode = inode_pid_map(&pids);
        let counters = sock_diag::tcp_bytes().unwrap_or_default();
        let now = Instant::now();
        let mut emitted = 0;
        let mut present: HashSet<u64> = HashSet::new();

        for row in read_tcp_rows() {
            let Some(&pid) = pid_by_inode.get(&row.inode) else {
                continue;
            };
            // A listening socket has no peer; it is a surface, not a connection.
            if row.remote.port() == 0 {
                continue;
            }
            present.insert(row.inode);
            let bytes = counters.get(&row.inode).copied().unwrap_or_default();

            let first_sight = {
                let Ok(mut live) = self.live.lock() else {
                    return emitted;
                };
                match live.get_mut(&row.inode) {
                    Some(socket) => {
                        socket.bytes_out = bytes.out;
                        socket.bytes_in = bytes.r#in;
                        None
                    }
                    None => {
                        live.insert(
                            row.inode,
                            LiveSocket {
                                local: row.local,
                                remote: row.remote,
                                pid,
                                first_seen: now,
                                bytes_out: bytes.out,
                                bytes_in: bytes.r#in,
                            },
                        );
                        Some((row.local, row.remote, pid))
                    }
                }
            };
            let Some((local_addr, remote_addr, pid)) = first_sight else {
                continue;
            };

            let event = NetEvent {
                timestamp: now,
                local_addr,
                remote_addr,
                pid,
                event_type: NetEventType::Created,
                sample_gap: false,
                bytes_out: 0,
                bytes_in: 0,
                duration_ms: 0,
            };
            if self.tx.send(event).is_ok() {
                emitted += 1;
            }
        }

        let closed = {
            let Ok(mut live) = self.live.lock() else {
                return emitted;
            };
            let gone: Vec<u64> = live
                .keys()
                .filter(|inode| !present.contains(*inode))
                .copied()
                .collect();
            gone.into_iter()
                .filter_map(|inode| live.remove(&inode))
                .collect::<Vec<LiveSocket>>()
        };
        for socket in closed {
            if self.tx.send(closed_event(&socket, now)).is_ok() {
                emitted += 1;
            }
        }

        emitted
    }

    /// Report a sampling gap when a tick took longer than the sampling period, i.e. when the
    /// snapshot did not cover its window. Returns whether a gap event was sent.
    pub fn emit_gap_if_overrun(&self, elapsed: Duration) -> bool {
        if elapsed <= self.period() {
            return false;
        }
        let event = NetEvent {
            timestamp: Instant::now(),
            local_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            remote_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0),
            pid: 0,
            event_type: NetEventType::SampleGap,
            sample_gap: true,
            bytes_out: 0,
            bytes_in: 0,
            duration_ms: 0,
        };
        self.tx.send(event).is_ok()
    }
}

/// The row that closes a connection: where it went, how much it moved, how long it was seen
/// open. A connection shorter than one period is never seen at all (§2), which is why this is
/// a sighting, not a log of every connection.
fn closed_event(socket: &LiveSocket, now: Instant) -> NetEvent {
    NetEvent {
        timestamp: now,
        local_addr: socket.local,
        remote_addr: socket.remote,
        pid: socket.pid,
        event_type: NetEventType::Closed,
        sample_gap: false,
        bytes_out: socket.bytes_out,
        bytes_in: socket.bytes_in,
        duration_ms: now.saturating_duration_since(socket.first_seen).as_millis() as u64,
    }
}

/// Parse `/proc/net/tcp`, which lists IPv4 sockets with hex addresses and an inode column.
pub fn read_tcp_rows() -> Vec<SocketRow> {
    let Ok(text) = fs::read_to_string("/proc/net/tcp") else {
        return Vec::new();
    };
    text.lines().skip(1).filter_map(parse_tcp_row).collect()
}

fn parse_tcp_row(line: &str) -> Option<SocketRow> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 10 {
        return None;
    }
    Some(SocketRow {
        local: parse_proc_addr(fields[1])?,
        remote: parse_proc_addr(fields[2])?,
        inode: fields[9].parse().ok()?,
    })
}

/// `/proc/net/tcp` prints the IPv4 address as a host-endian `u32` and the port in hex, so the
/// address bytes are read little-endian (`0100007F` → `127.0.0.1`).
fn parse_proc_addr(field: &str) -> Option<SocketAddr> {
    let (ip_hex, port_hex) = field.split_once(':')?;
    let ip = u32::from_str_radix(ip_hex, 16).ok()?;
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    Some(SocketAddr::new(
        IpAddr::V4(Ipv4Addr::from(ip.to_le_bytes())),
        port,
    ))
}

/// Map socket inode → pid for the given pids, from the `socket:[inode]` links in their fds.
fn inode_pid_map(pids: &[u32]) -> HashMap<u64, u32> {
    let mut map = HashMap::new();
    for &pid in pids {
        let Ok(entries) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue; // the pid exited between ticks
        };
        for entry in entries.flatten() {
            let Ok(target) = fs::read_link(entry.path()) else {
                continue;
            };
            let Some(rest) = target.to_str().and_then(|t| t.strip_prefix("socket:[")) else {
                continue;
            };
            let Some(inode) = rest.strip_suffix(']').and_then(|n| n.parse().ok()) else {
                continue;
            };
            map.insert(inode, pid);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_net_event_creation() {
        let event = NetEvent {
            timestamp: Instant::now(),
            local_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 12345),
            remote_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 80),
            pid: 1,
            event_type: NetEventType::Created,
            sample_gap: false,
            bytes_out: 0,
            bytes_in: 0,
            duration_ms: 0,
        };
        assert!(event.pid > 0);
        assert_eq!(event.event_type, NetEventType::Created);
        assert!(!event.sample_gap);
    }

    #[test]
    fn test_net_event_sample_gap() {
        let event = NetEvent {
            timestamp: Instant::now(),
            local_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 0),
            remote_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 0),
            pid: 0,
            event_type: NetEventType::SampleGap,
            sample_gap: true,
            bytes_out: 0,
            bytes_in: 0,
            duration_ms: 0,
        };
        assert!(event.sample_gap);
        assert_eq!(event.event_type, NetEventType::SampleGap);
    }

    #[test]
    fn test_sensor_net_lifecycle() {
        let (tx, _rx) = mpsc::channel::<NetEvent>();
        let sensor = SensorNet::new(tx);
        assert!(!sensor.is_running(), "a fresh sensor is idle");
        sensor.start();
        assert!(sensor.is_running(), "start must mark the sensor running");
        thread::sleep(Duration::from_millis(500));
        sensor.stop();
        assert!(!sensor.is_running(), "stop must clear the running flag");
    }

    #[test]
    fn net_tick_overrun_emits_one_gap() {
        let (tx, rx) = mpsc::channel::<NetEvent>();
        let sensor = SensorNet::new(tx);

        // A tick inside the period covered its window, so nothing is missing.
        assert!(!sensor.emit_gap_if_overrun(Duration::from_millis(10)));
        assert!(rx.try_recv().is_err(), "an on-time tick reports no gap");

        // A tick longer than the period left a hole in the coverage.
        assert!(sensor.emit_gap_if_overrun(sensor.interval + Duration::from_millis(1)));
        let gap = rx.recv_timeout(Duration::from_secs(1)).expect("gap event");
        assert_eq!(gap.event_type, NetEventType::SampleGap);
        assert!(gap.sample_gap);
        assert_eq!(gap.pid, 0);
    }

    #[test]
    fn net_loopback_address_is_parsed_from_proc_format() {
        // `0100007F:1F90` is 127.0.0.1:8080 as /proc/net/tcp prints it.
        let addr = parse_proc_addr("0100007F:1F90").expect("parse");
        assert_eq!(addr, "127.0.0.1:8080".parse().unwrap());
    }

    #[test]
    fn test_pid_debounce_250ms() {
        let mut debounce = PidDebounce::new(250);
        // First report should be immediate (last_reported initialized to now - 250ms)
        assert!(debounce.should_report());
        // Wait 50ms — should not report (only 50ms elapsed since last report)
        std::thread::sleep(Duration::from_millis(50));
        // After 50ms, elapsed = 50ms < 250ms, should NOT report
        assert!(
            !debounce.should_report(),
            "After 50ms, should not report (elapsed=50ms < 250ms)"
        );
        // Wait another 200ms — total 250ms since first report, should report at boundary
        std::thread::sleep(Duration::from_millis(200));
        // After 250ms total, elapsed = 250ms >= 250ms, should report
        assert!(
            debounce.should_report(),
            "After 250ms total, should report (elapsed=250ms >= 250ms)"
        );
        // Wait another 10ms — total 260ms since first report, only 10ms since last report, should NOT report
        std::thread::sleep(Duration::from_millis(10));
        // After 10ms since last report, elapsed = 10ms < 250ms, should NOT report
        assert!(
            !debounce.should_report(),
            "After 10ms since last report, should not report (elapsed=10ms < 250ms)"
        );
    }
}
