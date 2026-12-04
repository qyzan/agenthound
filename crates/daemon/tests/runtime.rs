//! T-128: the run loop puts sensor observations into the store.
//! T-129: the detector turns a stored event into an envelope in the alert file.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agenthound_core::Store;
use agenthound_core::ipc::{Request, Response};
use daemon::{RunConfig, run};
use detect::parse_rule;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-runtime-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn config(dir: &Path, watch_dirs: Vec<PathBuf>) -> RunConfig {
    RunConfig {
        store_path: dir.join("events.db"),
        alert_path: dir.join("alerts.jsonl"),
        watch_dirs,
        rules: Vec::new(),
        socket_path: None,
        socket_required: false,
        run_for: Some(Duration::from_millis(600)),
    }
}

/// One request over the daemon's socket, with a read timeout so a daemon that never answers
/// fails the test instead of hanging it.
fn ask(socket: &Path, request: &Request) -> Response {
    let mut stream = agenthound_core::ipc::connect(socket).expect("connect to the daemon");
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .expect("read timeout");
    let line = serde_json::to_string(request).expect("request json");
    stream.write_all(line.as_bytes()).expect("write request");
    stream.write_all(b"\n").expect("write newline");

    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => {
                buf.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            Err(error) => panic!("no answer from the daemon: {error}"),
        }
    }
    serde_json::from_slice(&buf).expect("the answer is a Response")
}

/// Poll until the daemon has bound its socket and published its token.
fn wait_for_token(socket: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(token) = agenthound_core::ipc::read_token(socket) {
            return token;
        }
        assert!(
            Instant::now() < deadline,
            "the daemon never published a token at {}",
            socket.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A rule that fires on an event the file sensor really emits.
fn file_write_rule() -> detect::ParsedRule {
    parse_rule(
        "id: TEST-DETECT-001\ntitle: an agent config file was written\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: file.write\nscore: 70\n",
    )
    .expect("the test rule parses")
}

/// Positive: a file the sensor sees becomes one row in the store.
#[test]
fn runtime_ingest_a_file_event_reaches_the_store() {
    let dir = temp_dir("ingest");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let config = config(&dir, vec![watch]);
    let report = run(&config).expect("the loop must ingest a file event");
    assert!(report.appended >= 1, "no event was appended");

    let store = Store::open(&config.store_path).expect("store");
    let rows = store.count().expect("count");
    assert!(rows >= 1, "the store is empty after a run: {rows}");

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a stored event that fires a rule becomes one envelope in the file sink, carrying
/// the evidence ids and the path the alert is about.
#[test]
fn runtime_detect_a_matching_event_reaches_the_alert_file() {
    let dir = temp_dir("detect");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let mut config = config(&dir, vec![watch]);
    config.rules = vec![file_write_rule()];

    let report = run(&config).expect("the loop must detect the file event");
    assert!(report.appended >= 1, "no event was appended");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    let line = text.lines().next().expect("one envelope per finding");
    let envelope: serde_yaml::Value = serde_yaml::from_str(line).expect("the envelope is JSON");
    assert_eq!(envelope["rule"]["id"].as_str(), Some("TEST-DETECT-001"));
    assert_eq!(envelope["severity"].as_str(), Some("High"));
    assert_eq!(envelope["schema"].as_str(), Some("agenthound.alert/v1"));
    let evidence = envelope["evidence"]
        .as_sequence()
        .expect("the envelope cites evidence ids");
    assert!(!evidence.is_empty(), "a finding must cite its events");
    assert!(
        envelope["subject"]["value"]
            .as_str()
            .unwrap_or_default()
            .ends_with(".env"),
        "subject should be the watched path: {:?}",
        envelope["subject"]["value"]
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: events that fire nothing write no envelope, so the alert file stays empty.
#[test]
fn runtime_detect_no_finding_writes_no_envelope() {
    let dir = temp_dir("detect-none");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join(".env"), "TOKEN=1\n").unwrap();

    let mut config = config(&dir, vec![watch]);
    // The daemon emits no net events, so this rule cannot fire.
    config.rules = vec![
        parse_rule(
            "id: TEST-DETECT-002\ntitle: egress\ntier: D3\nseverity: high\non: event\nmatch:\n  kind: net.egress\nscore: 70\n",
        )
        .expect("the test rule parses"),
    ];

    let report = run(&config).expect("the loop runs without a finding");
    assert!(report.appended >= 1, "the loop still ingested events");

    let written = fs::read_to_string(&config.alert_path).unwrap_or_default();
    assert!(
        written.is_empty(),
        "no finding may produce an envelope: {written}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: `status.get` answers from the sensors this run started, and `events.subscribe`
/// carries the event the store just accepted.
#[test]
fn runtime_ipc_status_and_events_come_from_the_live_loop() {
    let dir = temp_dir("ipc-status");
    let watch = dir.join("home").join(".claude");
    fs::create_dir_all(&watch).unwrap();
    fs::write(watch.join("settings.json"), "{}\n").unwrap();

    let mut config = config(&dir, vec![watch]);
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(1_500));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);

    let status = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token.clone()),
        },
    );
    assert!(status.ok, "status.get failed: {status:?}");
    let result = status.result.expect("status result");
    assert_eq!(
        result["verdict"].as_str(),
        Some("Watching, nothing suspicious")
    );
    let sensors = result["sensors"].as_array().expect("sensors array");
    assert!(
        sensors.iter().any(|s| s.as_str() == Some("sensor-file")),
        "the file sensor must be reported live: {sensors:?}"
    );
    assert!(
        sensors.iter().any(|s| s.as_str() == Some("sensor-process")),
        "the process sensor must be reported live: {sensors:?}"
    );

    // The coalescer holds the appended event until its 250 ms window closes.
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let batch = ask(
            &socket,
            &Request {
                method: "events.subscribe".to_string(),
                token: Some(token.clone()),
            },
        );
        let result = batch.result.expect("subscribe result");
        if let Some(events) = result["events"].as_array()
            && !events.is_empty()
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "no event was published to the subscriber within 2 s"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    runner
        .join()
        .expect("the loop thread joins")
        .expect("the run succeeds");
    assert!(
        !socket.exists(),
        "the socket must be removed on shutdown: {}",
        socket.display()
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a request without a token is refused, and shutdown removes the socket.
#[test]
fn runtime_ipc_refuses_a_tokenless_request_and_removes_the_socket() {
    let dir = temp_dir("ipc-token");
    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(800));

    let runner = std::thread::spawn(move || run(&config));
    wait_for_token(&socket);

    let response = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: None,
        },
    );
    assert!(!response.ok, "a tokenless request must be refused");
    assert_eq!(response.error.as_deref(), Some("missing token"));

    runner
        .join()
        .expect("the loop thread joins")
        .expect("the run succeeds");
    assert!(
        !socket.exists(),
        "the socket must be removed on shutdown: {}",
        socket.display()
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a store path under a regular file cannot open, and the error names that path
/// instead of reporting a silent success.
#[test]
fn runtime_ingest_bad_store_path_exits_nonzero() {
    let dir = temp_dir("bad-store");
    let blocker = dir.join("blocked");
    fs::write(&blocker, "not a directory").unwrap();

    let config = RunConfig {
        store_path: blocker.join("events.db"),
        alert_path: dir.join("alerts.jsonl"),
        watch_dirs: Vec::new(),
        rules: Vec::new(),
        socket_path: None,
        socket_required: false,
        run_for: Some(Duration::from_millis(100)),
    };

    let error = run(&config).expect_err("a store path under a file cannot open");
    let message = error.to_string();
    assert!(
        message.contains("blocked"),
        "the error must name the path: {message}"
    );

    let _ = fs::remove_dir_all(&dir);
}
