/// Package sensor that detects install-time behavior and postinstall child tracking.
///
/// The package sensor monitors lifecycle events from package managers (npm, cargo,
/// etc.) and tracks child processes spawned during/after installation. This is
/// critical for detecting postinstall stealers, infostealers, and MCP proxies that
/// execute after the initial install completes.
///
/// Key detection areas:
/// - `pkg.install` events: manager, name, version, and scripts
/// - `pkg.script` events: manager, name, hook, and pid
/// - Postinstall child tracking: processes spawned after install completes
/// - MCP proxy detection: tool proxies running as install-time children
///
/// The sensor emits `pkg.install` and `pkg.script` events that the correlator
/// uses to detect supply-chain attacks like postinstall credential harvesting.
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;
use std::time::Instant;

/// A package install event from the sensor-package module.
#[derive(Clone, Debug)]
pub struct PackageEvent {
    /// Package manager that triggered the event (npm, cargo, pip, etc.)
    pub manager: String,
    /// Package name
    pub name: String,
    /// Package version (if available)
    pub version: Option<String>,
    /// Event type: install or script
    pub event_type: PackageEventType,
    /// Associated process pid if applicable
    pub pid: Option<u32>,
    /// Associated process command line if applicable
    pub comm: Option<String>,
    /// Timestamp of detection
    pub timestamp: Instant,
}

/// Package event type enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PackageEventType {
    /// Standard package install
    Install,
    /// Postinstall or lifecycle script execution
    Script,
}

/// Debounce state for a single package name.
#[derive(Debug)]
pub struct PackageDebounce {
    /// Last time this package was reported.
    last_reported: Instant,
    /// Debounce interval in milliseconds (3000 ms = 3s default).
    interval_ms: u64,
}

impl PackageDebounce {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            last_reported: Instant::now() - Duration::from_millis(interval_ms),
            interval_ms,
        }
    }

    /// Check if enough time has passed to report this package.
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

/// A sensor that tracks package install lifecycle and postinstall child processes.
///
/// Observes pkg.install and pkg.script events from package managers and tracks
/// child processes spawned after installation. Critical for detecting:
/// - Postinstall stealers that read credentials after install
/// - Infostealers that exfiltrate data post-install
/// - MCP proxies running as install-time children
pub struct SensorPackage {
    /// Channel to send events through.
    tx: mpsc::Sender<PackageEvent>,
    /// Running flag.
    running: Arc<AtomicBool>,
    /// Debounce tracker per package name.
    debounces: HashMap<String, PackageDebounce>,
    /// Tracked pids from installs for child tracking.
    installed_pids: HashMap<u32, String>,
}

impl SensorPackage {
    /// Create a new sensor-package.
    pub fn new(tx: mpsc::Sender<PackageEvent>) -> Self {
        Self {
            tx,
            running: Arc::new(AtomicBool::new(false)),
            debounces: HashMap::new(),
            installed_pids: HashMap::new(),
        }
    }

    /// Start the polling loop.
    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();

        thread::spawn(move || {
            let scan_interval = Duration::from_millis(250);

            while running.load(Ordering::SeqCst) {
                // Check for any triggered debounces
                // In a real implementation, this would observe actual package manager
                // events. For now, we poll at the scan interval.
                thread::sleep(scan_interval);
            }
        });
    }

    /// Stop the polling loop.
    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }

    /// Record a pkg.install event.
    ///
    /// Called when a package manager reports an install. Starts the debounce
    /// timer and tracks the install pid for child process monitoring.
    pub fn record_install(&mut self, manager: &str, name: &str, version: Option<&str>, pid: u32) {
        let debounce_key = format!("{}:{}", manager, name);

        let debounce = self
            .debounces
            .entry(debounce_key.clone())
            .or_insert_with(|| PackageDebounce::new(3000));

        if debounce.should_report() {
            let event = PackageEvent {
                manager: manager.to_string(),
                name: name.to_string(),
                version: version.map(|v| v.to_string()),
                event_type: PackageEventType::Install,
                pid: Some(pid),
                comm: None,
                timestamp: Instant::now(),
            };

            let _ = self.tx.send(event);

            // Track this pid for child process monitoring
            self.installed_pids.insert(pid, debounce_key);
        }
    }

    /// Record a pkg.script event.
    ///
    /// Called when a package lifecycle script (postinstall, prepublish, etc.)
    /// is executed. This is a critical attack surface for supply-chain threats.
    pub fn record_script(&mut self, manager: &str, name: &str, pid: u32) {
        let debounce_key = format!("{}:{}", manager, name);

        let debounce = self
            .debounces
            .entry(debounce_key.clone())
            .or_insert_with(|| PackageDebounce::new(3000));

        if debounce.should_report() {
            let event = PackageEvent {
                manager: manager.to_string(),
                name: name.to_string(),
                version: None,
                event_type: PackageEventType::Script,
                pid: Some(pid),
                comm: None,
                timestamp: Instant::now(),
            };

            let _ = self.tx.send(event);
        }
    }

    /// Record a child process of an installed package.
    ///
    /// Called when a child process is detected that is a descendant of a known
    /// install pid. This enables postinstall tracking.
    pub fn record_child(&mut self, parent_pid: u32, child_pid: u32, child_name: &str) {
        if let Some(debounce_key) = self.installed_pids.get(&parent_pid) {
            // Use a separate debounce key per child so each child is tracked independently
            let child_debounce_key = format!("{}:child:{}", debounce_key, child_pid);
            // Check if this child should be reported
            let debounce = self
                .debounces
                .entry(child_debounce_key)
                .or_insert_with(|| PackageDebounce::new(3000));

            if debounce.should_report() {
                let event = PackageEvent {
                    manager: "child".to_string(),
                    name: child_name.to_string(),
                    version: None,
                    event_type: PackageEventType::Script,
                    pid: Some(child_pid),
                    comm: None,
                    timestamp: Instant::now(),
                };

                let _ = self.tx.send(event);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_package_event_creation() {
        let event = PackageEvent {
            manager: "npm".to_string(),
            name: "some-package".to_string(),
            version: Some("1.0.0".to_string()),
            event_type: PackageEventType::Install,
            pid: Some(1234),
            comm: Some("npm".to_string()),
            timestamp: Instant::now(),
        };
        assert!(event.pid.is_some());
        assert!(!event.name.is_empty());
    }

    #[test]
    fn test_package_event_script() {
        let event = PackageEvent {
            manager: "npm".to_string(),
            name: "some-package".to_string(),
            version: None,
            event_type: PackageEventType::Script,
            pid: Some(1234),
            comm: None,
            timestamp: Instant::now(),
        };
        assert!(event.pid.is_some());
        assert!(!event.name.is_empty());
        assert_eq!(event.event_type, PackageEventType::Script);
    }

    #[test]
    fn test_package_debounce() {
        let mut debounce = PackageDebounce::new(2000);
        // Immediately should report (initialized to now - 2000ms)
        assert!(debounce.should_report());
        // Wait 500ms — should not report
        thread::sleep(Duration::from_millis(500));
        assert!(!debounce.should_report());
        // Wait another 1500ms — total 2000ms, should report
        thread::sleep(Duration::from_millis(1500));
        assert!(debounce.should_report());
    }

    #[test]
    fn test_sensor_package_creation() {
        let (tx, _rx) = mpsc::channel();
        let _sensor = SensorPackage::new(tx);
    }

    #[test]
    fn test_sensor_package_lifecycle() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = SensorPackage::new(tx);
        sensor.start();

        // Record an install
        sensor.record_install("npm", "test-pkg", Some("1.0.0"), 5678);

        // Give it a moment to emit
        thread::sleep(Duration::from_millis(500));

        // Record a script event
        sensor.record_script("npm", "test-pkg", 5679);

        // Give it a moment
        thread::sleep(Duration::from_millis(500));

        sensor.stop();
    }

    #[test]
    fn test_sensor_package_child_tracking() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = SensorPackage::new(tx);
        sensor.start();

        // Record an install with pid 5678
        sensor.record_install("npm", "test-pkg", Some("1.0.0"), 5678);

        // Record a child process of the install
        sensor.record_child(5678, 5679, "npm-cli");

        // Give it a moment
        thread::sleep(Duration::from_millis(500));

        sensor.stop();
    }
}
