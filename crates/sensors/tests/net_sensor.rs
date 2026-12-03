use sensors::{NetEvent, NetEventType, PidDebounce, SensorNet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::mpsc;
use std::time::Duration;

#[test]
fn net_event_creation() {
    let event = NetEvent {
        timestamp: std::time::Instant::now(),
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
fn net_event_sample_gap() {
    let event = NetEvent {
        timestamp: std::time::Instant::now(),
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
fn net_sensor_lifecycle() {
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
