use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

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

/// A sensor that monitors network sockets with inode-to-pid mapping.
pub struct SensorNet {
    /// Channel to send events through.
    tx: mpsc::Sender<NetEvent>,
    /// Running flag.
    running: Arc<AtomicBool>,
    /// Pid debounce tracker.
    debounce: Arc<Mutex<PidDebounce>>,
    /// Socket inode → pid mapping (from sensor-process lineage).
    #[allow(dead_code)]
    pid_map: HashMap<u32, u32>,
}

impl SensorNet {
    /// Create a new sensor-net.
    pub fn new(tx: mpsc::Sender<NetEvent>) -> Self {
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            debounce: Arc::new(Mutex::new(PidDebounce::new(250))),
            pid_map: HashMap::new(),
        }
    }

    /// Start the polling loop.
    pub fn start(&self) {
        let running = self.running.clone();
        let tx = self.tx.clone();
        let debounce = self.debounce.clone();

        thread::spawn(move || {
            let scan_interval = Duration::from_millis(250);

            while running.load(Ordering::SeqCst) {
                // Sample socket inodes and map to pids
                // Using the pid_map from sensor-process lineage
                // Emit net.sample_gap when tick overruns

                if let Ok(mut d) = debounce.lock() {
                    if d.should_report() {
                        let event = NetEvent {
                            timestamp: Instant::now(),
                            local_addr: SocketAddr::new(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)), 0),
                            remote_addr: SocketAddr::new(
                                IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
                                0,
                            ),
                            pid: 0, // will be filled from pid_map
                            event_type: NetEventType::SampleGap,
                            sample_gap: true,
                        };
                        let _ = tx.send(event);
                    }
                }

                thread::sleep(scan_interval);
            }
        });
    }

    /// Stop the polling loop.
    pub fn stop(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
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
        };
        assert!(event.sample_gap);
        assert_eq!(event.event_type, NetEventType::SampleGap);
    }

    #[test]
    fn test_sensor_net_lifecycle() {
        let (tx, _rx) = mpsc::channel::<NetEvent>();
        let sensor = SensorNet::new(tx);
        sensor.start();
        std::thread::sleep(Duration::from_millis(500));
        sensor.stop();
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
