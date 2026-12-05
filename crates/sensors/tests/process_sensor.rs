use sensors::{PidDebounce, ProcInfo, ProcessEvent, ProcessEventType, ProcessState, SensorProcess};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn process_event_creation() {
    let event = ProcessEvent {
        pid: 1,
        ppid: 0,
        comm: "test".to_string(),
        state: ProcessState::Running,
        event_type: ProcessEventType::Loaded,
        timestamp: Instant::now(),
        start_time: 0,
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
    assert!(!sensor.is_running());
    sensor.start();
    assert!(sensor.is_running(), "start must mark the sensor running");
    std::thread::sleep(Duration::from_millis(200));
    sensor.stop();
    assert!(!sensor.is_running(), "stop must clear the running flag");
}

/// Positive: a process that appears and then exits produces exactly one `Created` and one
/// `Exited` event, and nothing else for its pid.
#[test]
fn process_spawn_and_exit_emit_two_events() {
    let (tx, _rx) = mpsc::channel::<ProcessEvent>();
    let sensor = SensorProcess::new(tx);

    // Baseline: everything already running is known, not news.
    assert!(
        sensor.poll_once().is_empty(),
        "the first poll only seeds lineage"
    );

    let mut child = Command::new("sleep")
        .arg("30")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep");
    let pid = child.id();

    let created = wait_for(
        &sensor,
        pid,
        ProcessEventType::Created,
        Duration::from_secs(5),
    );
    assert_eq!(
        created.len(),
        1,
        "one Created event for pid {pid}: {created:?}"
    );
    assert!(created[0].ppid > 0, "the event carries the parent pid");
    assert!(!created[0].comm.is_empty(), "the event carries comm");

    // Still running: no repeats, and the lineage still names the image. (Other processes on
    // the machine come and go, so only this pid is asserted.)
    let repeats: Vec<ProcessEvent> = sensor
        .poll_once()
        .into_iter()
        .filter(|event| event.pid == pid)
        .collect();
    assert!(
        repeats.is_empty(),
        "an unchanged running process is not re-reported: {repeats:?}"
    );
    assert_eq!(sensor.lineage_comm(pid).as_deref(), Some("sleep"));

    child.kill().expect("kill the child");
    child.wait().expect("reap the child");

    let exited = wait_for(
        &sensor,
        pid,
        ProcessEventType::Exited,
        Duration::from_secs(5),
    );
    assert_eq!(
        exited.len(),
        1,
        "one Exited event for pid {pid}: {exited:?}"
    );
    assert_eq!(
        exited[0].comm, "sleep",
        "the exit names the image that died"
    );
    assert_eq!(
        sensor.lineage_comm(pid),
        None,
        "the lineage entry is dropped"
    );

    // Nothing more about that pid after it is gone.
    let after = sensor.poll_once();
    assert!(
        after.iter().all(|event| event.pid != pid),
        "a dead pid is not reported again: {after:?}"
    );
}

/// The started loop is not a sleep: a child that appears is reported without a manual poll.
#[test]
fn process_started_sensor_reports_a_child() {
    let (tx, rx) = mpsc::channel::<ProcessEvent>();
    let mut sensor = SensorProcess::new(tx);
    sensor.start();
    // Let the first iteration seed the baseline, so the child is news rather than scenery.
    std::thread::sleep(Duration::from_millis(300));

    let mut child = Command::new("sleep")
        .arg("30")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep");
    let pid = child.id();

    let created = wait_channel(&rx, pid, ProcessEventType::Created, Duration::from_secs(10));
    assert!(created, "the running sensor must report the new child");

    child.kill().expect("kill the child");
    child.wait().expect("reap the child");

    let exited = wait_channel(&rx, pid, ProcessEventType::Exited, Duration::from_secs(10));
    assert!(exited, "the running sensor must report the exit");
    sensor.stop();
}

/// Negative: a process that does not change is never reported.
#[test]
fn process_unchanged_pid_emits_no_events() {
    let (tx, _rx) = mpsc::channel::<ProcessEvent>();
    let sensor = SensorProcess::new(tx);
    let me = std::process::id();

    assert!(
        sensor.poll_once().is_empty(),
        "the first poll only seeds lineage"
    );
    let seeded_comm = sensor.lineage_comm(me);
    assert!(
        seeded_comm.is_some(),
        "our own pid is tracked after the baseline"
    );

    for round in 0..3 {
        let events = sensor.poll_once();
        let mine: Vec<&ProcessEvent> = events.iter().filter(|event| event.pid == me).collect();
        assert!(
            mine.is_empty(),
            "poll {round} reported an unchanged process: {mine:?}"
        );
    }

    assert_eq!(
        sensor.lineage_comm(me),
        seeded_comm,
        "a stable process keeps its lineage entry"
    );
}

/// Exec replaces the image behind a pid, so the cached lineage is invalidated and rebuilt.
#[test]
fn process_exec_invalidates_lineage() {
    let (tx, rx) = mpsc::channel::<ProcessEvent>();
    let sensor = SensorProcess::new(tx);

    let before = ProcInfo {
        pid: 4242,
        ppid: 1000,
        comm: "sh".to_string(),
        state: ProcessState::Sleeping,
        start_time: 77,
    };
    assert!(
        sensor.observe(std::slice::from_ref(&before)).is_empty(),
        "the first observation is the baseline"
    );
    assert_eq!(sensor.lineage_comm(4242).as_deref(), Some("sh"));

    let after = ProcInfo {
        comm: "sleep".to_string(),
        ..before.clone()
    };
    let events = sensor.observe(std::slice::from_ref(&after));
    assert_eq!(events.len(), 1, "an exec is one event: {events:?}");
    assert_eq!(events[0].event_type, ProcessEventType::Exec);
    assert_eq!(events[0].comm, "sleep");
    assert_eq!(
        sensor.lineage_comm(4242).as_deref(),
        Some("sleep"),
        "the lineage names the image that is running now"
    );

    // The new image is stable, so nothing more is reported.
    assert!(sensor.observe(std::slice::from_ref(&after)).is_empty());

    // The events also reach the channel for downstream consumers.
    let sent: Vec<ProcessEvent> = drain(&rx);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].event_type, ProcessEventType::Exec);
}

/// A reused pid is an exit plus a birth, never an exec.
#[test]
fn process_reused_pid_is_exit_then_created() {
    let sensor = SensorProcess::new(mpsc::channel().0);
    let first = ProcInfo {
        pid: 500,
        ppid: 1,
        comm: "old".to_string(),
        state: ProcessState::Sleeping,
        start_time: 10,
    };
    sensor.observe(std::slice::from_ref(&first));

    let second = ProcInfo {
        comm: "new".to_string(),
        start_time: 99,
        ..first.clone()
    };
    let events = sensor.observe(std::slice::from_ref(&second));
    let kinds: Vec<ProcessEventType> = events
        .iter()
        .map(|event| event.event_type.clone())
        .collect();
    assert_eq!(
        kinds,
        vec![ProcessEventType::Exited, ProcessEventType::Created],
        "a different start time means a different process"
    );
    assert_eq!(sensor.lineage_comm(500).as_deref(), Some("new"));
}

fn wait_for(
    sensor: &SensorProcess,
    pid: u32,
    wanted: ProcessEventType,
    timeout: Duration,
) -> Vec<ProcessEvent> {
    let deadline = Instant::now() + timeout;
    let mut found = Vec::new();
    while Instant::now() < deadline {
        for event in sensor.poll_once() {
            if event.pid == pid && event.event_type == wanted {
                found.push(event);
            }
        }
        if !found.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    found
}

fn wait_channel(
    rx: &mpsc::Receiver<ProcessEvent>,
    pid: u32,
    wanted: ProcessEventType,
    timeout: Duration,
) -> bool {
    let deadline = Instant::now() + timeout;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(event) if event.pid == pid && event.event_type == wanted => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
    }
    false
}

fn drain(rx: &mpsc::Receiver<ProcessEvent>) -> Vec<ProcessEvent> {
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    events
}
