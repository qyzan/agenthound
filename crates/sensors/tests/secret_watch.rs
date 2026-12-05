//! T-203: the secret watcher reports a *read* of a credential path with its class and never
//! reads the file itself, and it stays asleep when nothing touches the directories.

use sensors::{CLASS_CLOUD, CLASS_SSH, SensorSecrets};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-secret-watch-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A home with the two directories the card names, each holding one secret.
fn fake_home(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    fs::create_dir_all(home.join(".aws")).unwrap();
    fs::write(home.join(".aws/credentials"), "aws_access_key_id = fake\n").unwrap();
    fs::create_dir_all(home.join(".ssh")).unwrap();
    fs::write(home.join(".ssh/config"), "Host fake\n").unwrap();
    home
}

fn wait_tid(sensor: &SensorSecrets) -> i32 {
    for _ in 0..100 {
        let tid = sensor.thread_id();
        if tid != 0 {
            return tid;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the watcher thread never recorded its tid");
}

/// The thread's own context switches, from the kernel's counters.
fn context_switches(tid: i32) -> u64 {
    let status = fs::read_to_string(format!("/proc/self/task/{tid}/status"))
        .expect("the watcher thread's /status");
    ["voluntary_ctxt_switches", "nonvoluntary_ctxt_switches"]
        .iter()
        .map(|key| {
            status
                .lines()
                .find(|line| line.starts_with(key))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|count| count.parse().ok())
                .unwrap_or(0)
        })
        .sum()
}

/// Positive: opening a secret file is reported with the class its directory carries — the
/// kernel's own open, not an event the test built.
#[test]
fn secret_watch_a_read_is_reported_with_its_class() {
    let dir = temp_dir("read");
    let home = fake_home(&dir);
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorSecrets::new(&home, &[], tx);
    sensor.start();
    // The watch is registered on the thread; a read before that has nothing to report it.
    wait_tid(&sensor);
    std::thread::sleep(Duration::from_millis(300));

    let aws = home.join(".aws/credentials");
    let content = fs::read(&aws).unwrap();
    assert!(!content.is_empty(), "the test read a real file");
    let read = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the open of a secret file is reported");
    assert_eq!(read.path, aws, "the read names the path");
    assert_eq!(read.class, CLASS_CLOUD, "an aws file is a cloud secret");

    let ssh = home.join(".ssh/config");
    let _ = fs::read(&ssh).unwrap();
    let read = rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the second read is reported too");
    assert_eq!(read.path, ssh);
    assert_eq!(
        read.class, CLASS_SSH,
        "the class follows the path, not the first read"
    );

    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: nothing touches the directories for five seconds, and the watcher thread does not
/// wake — a watcher that polls would show the switches here (T-182's measurement).
#[test]
fn secret_watch_is_quiet_when_nothing_touches_the_dir() {
    let dir = temp_dir("quiet");
    let home = fake_home(&dir);
    let (tx, rx) = mpsc::channel();
    let mut sensor = SensorSecrets::new(&home, &[], tx);
    sensor.start();
    let tid = wait_tid(&sensor);

    std::thread::sleep(Duration::from_millis(200));
    let before = context_switches(tid);
    std::thread::sleep(Duration::from_secs(5));
    let after = context_switches(tid);

    assert!(
        after - before <= 2,
        "an idle watcher must not tick: {} switches in 5 s",
        after - before
    );
    assert!(
        rx.try_recv().is_err(),
        "nothing touched the secrets, so nothing is reported"
    );
    sensor.stop();
    let _ = fs::remove_dir_all(&dir);
}
