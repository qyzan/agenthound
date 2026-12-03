use sensors::{PackageDebounce, PackageEvent, PackageEventType, SensorPackage};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn package_event_creation() {
    let event = PackageEvent {
        manager: "npm".to_string(),
        name: "some-package".to_string(),
        version: Some("1.0.0".to_string()),
        event_type: PackageEventType::Install,
        pid: Some(1234),
        comm: Some("npm".to_string()),
        timestamp: std::time::Instant::now(),
    };
    assert!(event.pid.is_some());
    assert!(!event.name.is_empty());
}

#[test]
fn package_event_script() {
    let event = PackageEvent {
        manager: "npm".to_string(),
        name: "some-package".to_string(),
        version: None,
        event_type: PackageEventType::Script,
        pid: Some(1234),
        comm: None,
        timestamp: std::time::Instant::now(),
    };
    assert!(event.pid.is_some());
    assert!(!event.name.is_empty());
    assert_eq!(event.event_type, PackageEventType::Script);
}

#[test]
fn package_debounce_works() {
    let mut debounce = PackageDebounce::new(200);
    assert!(debounce.should_report());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!debounce.should_report());
    std::thread::sleep(Duration::from_millis(150));
    assert!(debounce.should_report());
}

#[test]
fn package_sensor_lifecycle() {
    let (tx, _rx) = mpsc::channel::<PackageEvent>();
    let mut sensor = SensorPackage::new(tx);
    sensor.start();
    std::thread::sleep(Duration::from_millis(500));
    sensor.stop();
}

#[test]
fn package_sensor_install_tracking() {
    let (tx, rx) = mpsc::channel::<PackageEvent>();
    let mut sensor = SensorPackage::new(tx);
    sensor.start();

    sensor.record_install("npm", "test-pkg", Some("1.0.0"), 5678);
    std::thread::sleep(Duration::from_millis(500));

    // Should have received an install event
    let event = rx.try_recv();
    assert!(event.is_ok());
    assert_eq!(event.unwrap().event_type, PackageEventType::Install);

    sensor.stop();
}

#[test]
fn package_sensor_script_tracking() {
    let (tx, rx) = mpsc::channel::<PackageEvent>();
    let mut sensor = SensorPackage::new(tx);
    sensor.start();

    sensor.record_script("npm", "test-pkg", 5679);
    std::thread::sleep(Duration::from_millis(500));

    // Should have received a script event
    let event = rx.try_recv();
    assert!(event.is_ok());
    assert_eq!(event.unwrap().event_type, PackageEventType::Script);

    sensor.stop();
}

#[test]
fn package_sensor_child_tracking() {
    let (tx, rx) = mpsc::channel::<PackageEvent>();
    let mut sensor = SensorPackage::new(tx);
    sensor.start();

    sensor.record_install("npm", "test-pkg", Some("1.0.0"), 5678);
    std::thread::sleep(Duration::from_millis(500));

    // First event should be install
    let event = rx.try_recv();
    assert!(event.is_ok());

    // Record a child process
    sensor.record_child(5678, 5679, "npm-cli");
    std::thread::sleep(Duration::from_millis(500));

    // Should have received a script event for the child
    let event = rx.try_recv();
    assert!(event.is_ok());
    assert_eq!(event.unwrap().event_type, PackageEventType::Script);

    sensor.stop();
}

#[test]
fn package_sensor_no_emit_for_untracked_parent() {
    let (tx, rx) = mpsc::channel::<PackageEvent>();
    let mut sensor = SensorPackage::new(tx);
    sensor.start();

    // Record a child without a parent install - should not emit
    sensor.record_child(9999, 8888, "orphan-child");
    std::thread::sleep(Duration::from_millis(500));

    // Should not have received any event
    let event = rx.try_recv();
    assert!(event.is_err());

    sensor.stop();
}
