use sensors::{CanaryChannel, CanarySensor, CanaryTouchEvent, CanaryWhere};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

#[test]
fn canary_touch_event_creation() {
    let event = CanaryTouchEvent {
        canary_id: "test-marker-123".to_string(),
        r#where: CanaryWhere::File,
        channel: CanaryChannel::File,
        timestamp: std::time::Instant::now(),
    };
    assert!(!event.canary_id.is_empty());
    assert_eq!(event.r#where, CanaryWhere::File);
    assert_eq!(event.channel, CanaryChannel::File);
}

#[test]
fn canary_sensor_creation() {
    let sensor = CanarySensor::new();
    assert!(!sensor.has_marker("nonexistent"));
}

#[test]
fn canary_marker_registration() {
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
fn canary_sensor_lifecycle() {
    let (tx, _rx) = mpsc::channel();
    let mut sensor = CanarySensor::new();
    sensor.set_tx(tx);
    sensor.start();
    thread::sleep(Duration::from_millis(200));
    sensor.stop();
}

#[test]
fn canary_detect_from_file() {
    let (tx, rx) = mpsc::channel();
    let mut sensor = CanarySensor::new();
    sensor.set_tx(tx);
    sensor.start();

    sensor.register_marker(
        "file-marker".to_string(),
        CanaryChannel::File,
        CanaryWhere::File,
    );
    sensor.detect_from_file("file-marker");

    thread::sleep(Duration::from_millis(200));
    sensor.stop();

    // Verify an event was emitted
    let event = rx.try_recv();
    assert!(event.is_ok());
    let event = event.unwrap();
    assert_eq!(event.canary_id, "file-marker");
    assert_eq!(event.channel, CanaryChannel::File);
}

#[test]
fn canary_detect_from_hook() {
    let (tx, rx) = mpsc::channel();
    let mut sensor = CanarySensor::new();
    sensor.set_tx(tx);
    sensor.start();

    sensor.register_marker(
        "hook-marker".to_string(),
        CanaryChannel::Hook,
        CanaryWhere::Hook,
    );
    sensor.detect_from_hook("hook-marker");

    thread::sleep(Duration::from_millis(200));
    sensor.stop();

    let event = rx.try_recv();
    assert!(event.is_ok());
    let event = event.unwrap();
    assert_eq!(event.canary_id, "hook-marker");
    assert_eq!(event.channel, CanaryChannel::Hook);
}

#[test]
fn canary_does_not_emit_for_unregistered_marker() {
    let (tx, rx) = mpsc::channel();
    let mut sensor = CanarySensor::new();
    sensor.set_tx(tx);
    sensor.start();

    // Don't register the marker
    sensor.detect_from_file("unknown-marker");

    thread::sleep(Duration::from_millis(200));
    sensor.stop();

    // No event should be emitted
    assert!(rx.try_recv().is_err());
}

#[test]
fn canary_refuses_name_matching_in_polling_profile() {
    // In a no-root polling profile, DNS/SNI name matching is not available.
    // The sensor can register and attempt detection, but the channel visibility
    // limitations are documented. This test verifies the sensor doesn't crash
    // when attempting DNS/SNI detection (but the events would require elevated
    // privileges to actually observe).
    let (tx, _rx) = mpsc::channel();
    let mut sensor = CanarySensor::new();
    sensor.set_tx(tx);
    sensor.start();

    sensor.register_marker(
        "dns-marker".to_string(),
        CanaryChannel::Dns,
        CanaryWhere::Dns,
    );
    sensor.detect_from_dns("dns-marker");

    thread::sleep(Duration::from_millis(200));
    sensor.stop();
}
