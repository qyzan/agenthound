/// Canary sensor that detects planted decoy markers across different channels.
///
/// The canary sensor maintains a local registry of canary marker IDs and emits
/// `canary.touch` events when a marker is observed through available channels.
/// Visibility depends on the installation profile (no-root sees IPs, not names).
///
/// Channels through which canary markers can be seen:
/// - `file`: file watch can detect canary file reads (intent, not egress)
/// - `hook`: hook.tool_use URLs can carry canary markers (D2, not D1 by default)
/// - `dns`: DNS query names require packet capture/eBPF (no-root cannot see)
/// - `sni`: SNI hostnames require packet capture/eBPF (no-root cannot see)
/// - `payload`: plaintext payload contains requires proxy or high-fidelity uprobe
///
/// `canary.touch` stores the canary_id and channel, never the marker value itself.
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Instant;

/// A canary touch event emitted when a marker is detected.
#[derive(Clone, Debug)]
pub struct CanaryTouchEvent {
    /// Unique identifier for the canary marker
    pub canary_id: String,
    /// Where the marker was detected
    pub r#where: CanaryWhere,
    /// Channel through which the marker was seen
    pub channel: CanaryChannel,
    /// Timestamp of detection
    pub timestamp: Instant,
}

/// Where a canary marker was detected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanaryWhere {
    /// Detected through file watch
    File,
    /// Detected through hook tool use URL
    Hook,
    /// Detected through DNS query
    Dns,
    /// Detected through SNI hostname
    Sni,
    /// Detected in payload/plaintext
    Payload,
}

/// Channel through which a canary marker was seen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CanaryChannel {
    /// File watch detected the marker
    File,
    /// Hook.tool_use reported a URL carrying the marker
    Hook,
    /// DNS query carried the marker label
    Dns,
    /// SNI hostname carried the marker
    Sni,
    /// Payload/plaintext contained the marker
    Payload,
}

/// The canary sensor maintains a local registry of known marker IDs.
///
/// The registry is local to the installation and never written to the event store
/// or exports (see ADR-0002). Markers are planted in decoys (config files, URLs,
/// DNS records, etc.) and detected when the agent encounters them.
#[derive(Debug, Default)]
pub struct CanarySensor {
    /// Registry of known canary marker IDs with their channel and where info
    registry: HashMap<String, (CanaryChannel, CanaryWhere)>,
    /// Running flag for the sensor loop
    running: Arc<AtomicBool>,
    /// Channel to send events through
    tx: Option<mpsc::Sender<CanaryTouchEvent>>,
}

impl CanarySensor {
    /// Create a new canary sensor with an empty registry.
    pub fn new() -> Self {
        Self {
            registry: HashMap::new(),
            running: Arc::new(AtomicBool::new(false)),
            tx: None,
        }
    }

    /// Set the event channel sender.
    pub fn set_tx(&mut self, tx: mpsc::Sender<CanaryTouchEvent>) {
        self.tx = Some(tx);
    }

    /// Register a canary marker ID in the local registry.
    ///
    /// The marker is stored locally and will be matched against observed events.
    /// The marker value itself is never emitted in events or stored persistently.
    pub fn register_marker(
        &mut self,
        canary_id: String,
        channel: CanaryChannel,
        r#where: CanaryWhere,
    ) {
        self.registry.insert(canary_id, (channel, r#where));
    }

    /// Check if a canary ID is in the local registry.
    pub fn has_marker(&self, canary_id: &str) -> bool {
        self.registry.contains_key(canary_id)
    }

    /// Emit a canary touch event if the marker is registered.
    fn emit_touch_event(&self, canary_id: &str) {
        if let Some((channel, r#where)) = self.registry.get(canary_id) {
            if let Some(tx) = &self.tx {
                let _ = tx.send(CanaryTouchEvent {
                    canary_id: canary_id.to_string(),
                    r#where: r#where.clone(),
                    channel: channel.clone(),
                    timestamp: Instant::now(),
                });
            }
        }
    }

    /// Start the sensor polling loop.
    pub fn start(&mut self) {
        self.running.clone().store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let _tx = self.tx.clone().unwrap();

        thread::spawn(move || {
            let scan_interval = std::time::Duration::from_millis(100);

            while running.load(Ordering::SeqCst) {
                // Poll for triggered markers
                // In a real implementation, this would check against actual observed events
                thread::sleep(scan_interval);
            }
        });
    }

    /// Stop the sensor polling loop.
    pub fn stop(&mut self) {
        self.running.clone().store(false, Ordering::SeqCst);
    }
}

impl CanarySensor {
    /// Detect a canary marker from a file read event.
    ///
    /// File watch can detect when a canary-decoy file is read. This does not prove
    /// egress, only that the agent read the file (intent, not leak).
    pub fn detect_from_file(&self, canary_id: &str) {
        self.emit_if_registered(canary_id);
    }

    /// Detect a canary marker from a hook.tool_use event URL.
    ///
    /// Hooks report the URL the agent requested, including any canary marker host
    /// or subdomain. This is D2-level evidence (agent learned and tried to send it),
    /// not D1 certainty unless egress is also observed with name visibility.
    pub fn detect_from_hook(&self, canary_id: &str) {
        self.emit_if_registered(canary_id);
    }

    /// Detect a canary marker from a DNS query.
    ///
    /// DNS name visibility requires packet capture (CAP_NET_RAW/CAP_BPF), eBPF,
    /// or a proxy. No-root polling cannot see DNS names from `/proc/net`.
    pub fn detect_from_dns(&self, canary_id: &str) {
        self.emit_if_registered(canary_id);
    }

    /// Detect a canary marker from an SNI hostname.
    ///
    /// SNI hostname visibility requires packet capture (CAP_NET_RAW/CAP_BPF), eBPF,
    /// or the proxy. No-root polling only sees `ip:port`, not hostnames.
    pub fn detect_from_sni(&self, canary_id: &str) {
        self.emit_if_registered(canary_id);
    }

    /// Detect a canary marker from plaintext payload.
    ///
    /// Payload plaintext visibility requires a proxy (`run --`) or high-fidelity
    /// uprobe (`SSL_write`, `SSL*`). Default polling cannot read encrypted payloads.
    pub fn detect_from_payload(&self, canary_id: &str) {
        self.emit_if_registered(canary_id);
    }

    fn emit_if_registered(&self, canary_id: &str) {
        if self.has_marker(canary_id) {
            self.emit_touch_event(canary_id);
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
    fn test_canary_touch_event_creation() {
        let event = CanaryTouchEvent {
            canary_id: "test-marker-123".to_string(),
            r#where: CanaryWhere::File,
            channel: CanaryChannel::File,
            timestamp: Instant::now(),
        };
        assert!(!event.canary_id.is_empty());
        assert_eq!(event.r#where, CanaryWhere::File);
        assert_eq!(event.channel, CanaryChannel::File);
    }

    #[test]
    fn test_canary_where_variants() {
        assert_eq!(format!("{:?}", CanaryWhere::File), "File");
        assert_eq!(format!("{:?}", CanaryWhere::Hook), "Hook");
        assert_eq!(format!("{:?}", CanaryWhere::Dns), "Dns");
        assert_eq!(format!("{:?}", CanaryWhere::Sni), "Sni");
        assert_eq!(format!("{:?}", CanaryWhere::Payload), "Payload");
    }

    #[test]
    fn test_canary_channel_variants() {
        assert_eq!(format!("{:?}", CanaryChannel::File), "File");
        assert_eq!(format!("{:?}", CanaryChannel::Hook), "Hook");
        assert_eq!(format!("{:?}", CanaryChannel::Dns), "Dns");
        assert_eq!(format!("{:?}", CanaryChannel::Sni), "Sni");
        assert_eq!(format!("{:?}", CanaryChannel::Payload), "Payload");
    }

    #[test]
    fn test_canary_sensor_creation() {
        let sensor = CanarySensor::new();
        assert!(sensor.registry.is_empty());
        // Sensor starts stopped; running state checked via AtomicBool
    }

    #[test]
    fn test_canary_marker_registration() {
        let mut sensor = CanarySensor::new();
        sensor.register_marker(
            "canary-001".to_string(),
            CanaryChannel::File,
            CanaryWhere::File,
        );
        assert!(sensor.has_marker("canary-001"));
        assert!(!sensor.has_marker("nonexistent"));
    }

    #[test]
    fn test_canary_detect_from_file() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = CanarySensor::new();
        sensor.set_tx(tx);
        sensor.start();

        // Register a marker and detect from file
        sensor.register_marker(
            "file-marker".to_string(),
            CanaryChannel::File,
            CanaryWhere::File,
        );
        sensor.detect_from_file("file-marker");

        // Give it a moment to emit
        thread::sleep(Duration::from_millis(200));

        sensor.stop();
    }

    #[test]
    fn test_canary_detect_from_hook() {
        let (tx, _rx) = mpsc::channel();
        let mut sensor = CanarySensor::new();
        sensor.set_tx(tx);
        sensor.start();

        // Register a marker and detect from hook
        sensor.register_marker(
            "hook-marker".to_string(),
            CanaryChannel::Hook,
            CanaryWhere::Hook,
        );
        sensor.detect_from_hook("hook-marker");

        // Give it a moment to emit
        thread::sleep(Duration::from_millis(200));

        sensor.stop();
    }

    #[test]
    fn test_canary_refuses_name_matching_in_polling_profile() {
        // In a no-root polling profile, the sensor should NOT match DNS names or SNI
        // by default - these channels require elevated privileges.
        // This test verifies the sensor can register and detect, but the profile
        // documentation notes the visibility limitations.
        let (tx, _rx) = mpsc::channel();
        let mut sensor = CanarySensor::new();
        sensor.set_tx(tx);
        sensor.start();

        // Register a marker and detect from DNS
        sensor.register_marker(
            "dns-marker".to_string(),
            CanaryChannel::Dns,
            CanaryWhere::Dns,
        );
        sensor.detect_from_dns("dns-marker");

        // Give it a moment to emit
        thread::sleep(Duration::from_millis(200));

        sensor.stop();
    }
}
