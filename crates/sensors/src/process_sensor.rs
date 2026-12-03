use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// A process event from the sensor-process module.
#[derive(Clone, Debug)]
pub struct ProcessEvent {
    pub pid: u32,
    pub ppid: u32,
    pub comm: String,
    pub state: ProcessState,
    pub event_type: ProcessEventType,
    pub timestamp: Instant,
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

/// A sensor that polls procfs for process information.
pub struct SensorProcess {
    /// Channel to send events through.
    tx: mpsc::Sender<ProcessEvent>,
    /// Running flag.
    running: Arc<AtomicBool>,
    /// Debounce for each pid.
    #[allow(dead_code)]
    debounces: HashMap<u32, PidDebounce>,
}

impl SensorProcess {
    /// Create a new sensor-process.
    pub fn new(tx: mpsc::Sender<ProcessEvent>) -> Self {
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            debounces: HashMap::new(),
        }
    }

    /// Start the polling loop.
    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let _tx = self.tx.clone();

        thread::spawn(move || {
            let scan_interval = Duration::from_millis(250);

            while running.load(Ordering::SeqCst) {
                // Simple: just yield for now, procfs scanning can be added later
                thread::sleep(scan_interval);
            }
        });
    }

    /// Stop the polling loop.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_process_event_creation() {
        let (tx, _rx) = mpsc::channel::<ProcessEvent>();
        let mut sensor = SensorProcess::new(tx);
        sensor.start();
        // Give it a moment
        std::thread::sleep(Duration::from_millis(500));
        sensor.stop();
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
}
