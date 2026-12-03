//! The netlink proc connector, exercised against real processes.
//!
//! Subscribing needs `CAP_NET_ADMIN`; where the kernel refuses, these tests skip instead of
//! failing, because polling is the documented fallback for an unprivileged daemon.

use sensors::{ProcConnector, ProcEventKind, ProcNotification};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn open_or_skip() -> Option<ProcConnector> {
    match ProcConnector::open() {
        Ok(connector) => Some(connector),
        Err(error) => {
            eprintln!("proc connector unavailable, skipping: {error}");
            None
        }
    }
}

fn wait_for(
    connector: &mut ProcConnector,
    pid: u32,
    kind: ProcEventKind,
    timeout: Duration,
) -> Option<ProcNotification> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        for notification in connector.drain() {
            if notification.pid == pid && notification.kind == kind {
                return Some(notification);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

/// Fork and exit of a real child arrive as netlink notifications.
#[test]
fn process_connector_delivers_fork_and_exit() {
    let Some(mut connector) = open_or_skip() else {
        return;
    };
    let _ = connector.drain(); // discard anything queued before the child exists

    let mut child = Command::new("sleep")
        .arg("30")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sleep");
    let pid = child.id();

    let fork = wait_for(
        &mut connector,
        pid,
        ProcEventKind::Fork,
        Duration::from_secs(5),
    )
    .expect("a fork notification for the child");
    assert_eq!(fork.pid, pid);
    assert_eq!(
        fork.ppid,
        std::process::id(),
        "a fork record names the parent"
    );

    child.kill().expect("kill the child");
    child.wait().expect("reap the child");

    let exit = wait_for(
        &mut connector,
        pid,
        ProcEventKind::Exit,
        Duration::from_secs(5),
    )
    .expect("an exit notification for the child");
    assert_eq!(exit.pid, pid);
}

/// Exec arrives for the pid whose image changed; the record carries no parent, so the sensor
/// reads `/proc/<pid>/stat` for it.
#[test]
fn process_connector_delivers_exec() {
    let Some(mut connector) = open_or_skip() else {
        return;
    };
    let _ = connector.drain();

    // The shell lingers briefly, then `exec` replaces the image inside the same pid.
    let mut child = Command::new("sh")
        .arg("-c")
        .arg("sleep 0.3; exec sleep 30")
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn sh");
    let pid = child.id();

    let exec = wait_for(
        &mut connector,
        pid,
        ProcEventKind::Exec,
        Duration::from_secs(5),
    );
    let exec = exec.expect("an exec notification for the child");
    assert_eq!(exec.pid, pid, "the exec names the pid that changed image");
    assert_eq!(
        sensors::read_proc_info(pid).map(|info| info.ppid),
        Some(std::process::id()),
        "the parent comes from procfs, not from the exec record"
    );

    child.kill().expect("kill the child");
    child.wait().expect("reap the child");
}
