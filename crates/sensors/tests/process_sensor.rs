use sensors::{PidDebounce, ProcessEvent, ProcessEventType, ProcessState, SensorProcess};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn process_event_creation() {
    let event = ProcessEvent {
        pid: 1,
        ppid: 0,
        comm: "test".to_string(),
        state: ProcessState::Running,
        event_type: ProcessEventType::Loaded,
        timestamp: std::time::Instant::now(),
    };
    assert!(event.pid > 0);
    assert!(!event.comm.is_empty());
}

#[test]
fn process_pid_debounce_works() {
    let mut debounce = PidDebounce::new(200);
    assert!(debounce.should_report());
    std::thread::sleep(Duration::from_millis(50));
    assert!(!debounce.should_report());
    std::thread::sleep(Duration::from_millis(150));
    assert!(debounce.should_report());
}

#[test]
fn process_sensor_lifecycle() {
    let (tx, _rx) = mpsc::channel::<ProcessEvent>();
    let mut sensor = SensorProcess::new(tx);
    sensor.start();
    std::thread::sleep(Duration::from_millis(500));
    sensor.stop();
}
