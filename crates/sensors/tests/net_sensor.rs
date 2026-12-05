use sensors::{NetEvent, NetEventType, PidDebounce, SensorNet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Command, Stdio};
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
        bytes_out: 0,
        bytes_in: 0,
        duration_ms: 0,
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
        bytes_out: 0,
        bytes_in: 0,
        duration_ms: 0,
    };
    assert!(event.sample_gap);
    assert_eq!(event.event_type, NetEventType::SampleGap);
}

#[test]
fn net_sensor_lifecycle() {
    let (tx, _rx) = mpsc::channel::<NetEvent>();
    let sensor = SensorNet::new(tx);
    assert!(!sensor.is_running(), "a fresh sensor is idle");
    sensor.start();
    assert!(sensor.is_running(), "start must mark the sensor running");
    std::thread::sleep(Duration::from_millis(500));
    sensor.stop();
    assert!(!sensor.is_running(), "stop must clear the running flag");
}

/// Positive: one loopback connection owned by a session pid is one sample.
#[test]
fn net_sensor_samples_a_loopback_connection_of_a_session_pid() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let remote = listener.local_addr().unwrap();
    // Connected but never accepted, so this process holds exactly one socket for it: the
    // client end. That is the inode the sensor maps back to our pid.
    let client = TcpStream::connect(remote).expect("connect loopback");
    let local = client.local_addr().unwrap();

    let (tx, rx) = mpsc::channel::<NetEvent>();
    let sensor = SensorNet::new(tx);
    sensor.set_session_pids(vec![std::process::id()]);

    sensor.sample_once();
    let first = drain(&rx);
    let mine: Vec<&NetEvent> = first
        .iter()
        .filter(|event| event.remote_addr == remote && event.local_addr == local)
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "one loopback connection of a session pid is one sample: {first:?}"
    );
    assert_eq!(mine[0].event_type, NetEventType::Created);
    assert!(!mine[0].sample_gap);
    assert_eq!(mine[0].pid, std::process::id());

    // A second tick must not report the same connected socket again.
    sensor.sample_once();
    let second = drain(&rx);
    assert!(
        !second
            .iter()
            .any(|event| event.remote_addr == remote && event.local_addr == local),
        "an already reported socket is not sampled twice: {second:?}"
    );

    drop(client);
    drop(listener);
}

/// Negative: a connection belonging to a pid outside the session is never reported.
#[test]
fn net_sensor_ignores_connections_outside_the_session() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let remote = listener.local_addr().unwrap();
    // The socket exists and belongs to this test process...
    let _client = TcpStream::connect(remote).expect("connect loopback");

    // ...but the session set holds a real, unrelated pid instead.
    let mut outsider = Command::new("sleep")
        .arg("30")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn an outsider process");
    let outsider_pid = outsider.id();
    assert_ne!(outsider_pid, std::process::id());

    let (tx, rx) = mpsc::channel::<NetEvent>();
    let sensor = SensorNet::new(tx);
    sensor.set_session_pids(vec![outsider_pid]);

    assert_eq!(
        sensor.sample_once(),
        0,
        "a socket outside the session pid set is not sampled"
    );
    assert!(
        drain(&rx).is_empty(),
        "no event may name a pid outside the session"
    );

    let _ = outsider.kill();
    let _ = outsider.wait();
}

fn drain(rx: &mpsc::Receiver<NetEvent>) -> Vec<NetEvent> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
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
