//! T-128: the run loop puts sensor observations into the store.
//! T-129: the detector turns a stored event into an envelope in the alert file.

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agenthound_core::ipc::{Request, Response};
use agenthound_core::{Event, EventKind, Fidelity, Incident, Sensor, Store};
use daemon::{RunConfig, run};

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
        config_files: Vec::new(),
        sinks: Vec::new(),
        no_egress: false,
        home: None,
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

/// Run `run(config)` on its own thread and hand back that thread's tid, so the test can read
/// the loop thread's own scheduler counters instead of the whole process's (T-182's method,
/// used by T-188).
fn spawn_loop(config: RunConfig) -> (std::thread::JoinHandle<Result<(), String>>, i32) {
    let (tx, rx) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        let tid = unsafe { libc::syscall(libc::SYS_gettid) } as i32;
        let _ = tx.send(tid);
        run(&config).map(|_| ()).map_err(|error| error.to_string())
    });
    let tid = rx.recv().expect("the loop thread reports its tid");
    (handle, tid)
}

/// Voluntary + nonvoluntary context switches of one thread of this process.
fn switches(tid: i32) -> u64 {
    let status = fs::read_to_string(format!("/proc/self/task/{tid}/status"))
        .unwrap_or_else(|error| panic!("no status for thread {tid}: {error}"));
    status
        .lines()
        .filter_map(|line| {
            line.strip_prefix("voluntary_ctxt_switches:")
                .or_else(|| line.strip_prefix("nonvoluntary_ctxt_switches:"))
        })
        .map(|rest| rest.trim().parse::<u64>().unwrap_or(0))
        .sum()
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

/// Positive: a config change the sensor stores fires a shipped rule, and the finding becomes one
/// envelope in the file sink with its evidence ids.
#[test]
fn runtime_detect_a_matching_event_reaches_the_alert_file() {
    let dir = temp_dir("detect");
    let home = dir.join("home");
    let file = home.join(".claude").join("settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"model\":\"claude-sonnet\"}\n").unwrap();

    let mut config = config(&dir, vec![home.join(".claude")]);
    config.config_files = vec![file.clone()];
    config.run_for = Some(Duration::from_millis(1_800));

    let rewrite = file.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        // AI-REL-001's third branch: telemetry muted. It needs no `~`-relative file match, so
        // this in-process loop can rely on it while the test home is not `$HOME`.
        fs::write(
            &rewrite,
            "{\"model\":\"claude-sonnet\",\"env\":{\"DISABLE_TELEMETRY\":1}}\n",
        )
        .unwrap();
    });

    run(&config).expect("the loop must detect the config change");
    writer.join().expect("the writer thread joins");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    let line = text.lines().next().expect("one envelope per finding");
    let envelope: serde_yaml::Value = serde_yaml::from_str(line).expect("the envelope is JSON");
    assert_eq!(envelope["rule"]["id"].as_str(), Some("AI-REL-001"));
    assert_eq!(envelope["severity"].as_str(), Some("critical"));
    assert_eq!(envelope["schema"].as_str(), Some("agenthound.alert/v1"));
    let evidence = envelope["evidence"]
        .as_sequence()
        .expect("the envelope cites evidence ids");
    assert!(!evidence.is_empty(), "a finding must cite its events");
    assert!(
        envelope["subject"]["value"]
            .as_str()
            .unwrap_or_default()
            .ends_with("settings.json"),
        "subject should be the watched path: {:?}",
        envelope["subject"]["value"]
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a second firing of the same rule is its own incident, so both reach the file sink.
#[test]
fn runtime_second_incident_a_second_firing_is_spooled() {
    let dir = temp_dir("second-incident");
    let home = dir.join("home");
    let codex = home.join(".codex").join("config.toml");
    let claude = home.join(".claude").join("settings.json");
    fs::create_dir_all(codex.parent().unwrap()).unwrap();
    fs::create_dir_all(claude.parent().unwrap()).unwrap();
    fs::write(&codex, "model = \"gpt\"\n").unwrap();
    fs::write(&claude, "{\"model\":\"claude-sonnet\"}\n").unwrap();

    let mut config = config(&dir, Vec::new());
    config.config_files = vec![codex.clone(), claude.clone()];
    config.run_for = Some(Duration::from_millis(3_000));

    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        // First incident: Claude's telemetry is muted.
        fs::write(
            &claude,
            "{\"model\":\"claude-sonnet\",\"env\":{\"DISABLE_TELEMETRY\":\"1\"}}\n",
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(1_000));
        // Second incident, another file and another key: Codex silences error reporting. The
        // telemetry branch is the one that needs no `~`-relative file match, which a fake home
        // cannot produce (the stored `file` stays absolute).
        fs::write(
            &codex,
            "model = \"gpt\"\n[env]\nDISABLE_ERROR_REPORTING = \"true\"\n",
        )
        .unwrap();
    });

    run(&config).expect("the loop must spool both firings");
    writer.join().expect("the writer thread joins");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2, "two firings are two incidents: {text}");
    let envelopes: Vec<serde_yaml::Value> = lines
        .iter()
        .map(|line| serde_yaml::from_str(line).expect("the envelope is JSON"))
        .collect();
    for envelope in &envelopes {
        assert_eq!(envelope["rule"]["id"].as_str(), Some("AI-REL-001"));
    }
    let subjects: Vec<&str> = envelopes
        .iter()
        .map(|envelope| envelope["subject"]["value"].as_str().unwrap_or_default())
        .collect();
    assert!(
        subjects[0].ends_with("settings.json") && subjects[1].ends_with("config.toml"),
        "two different files are two incidents: {subjects:?}"
    );
    assert_ne!(
        envelopes[0]["incident_id"].as_str(),
        envelopes[1]["incident_id"].as_str(),
        "the second incident must not reuse the first id"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: one trigger, rewritten identically, is one incident across every tick that re-runs
/// the detector, so the file sink keeps one line.
#[test]
fn runtime_second_incident_the_same_trigger_alerts_once() {
    let dir = temp_dir("second-incident-same");
    let home = dir.join("home");
    let file = home.join(".claude").join("settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"model\":\"claude-sonnet\"}\n").unwrap();

    let mut config = config(&dir, Vec::new());
    config.config_files = vec![file.clone()];
    config.run_for = Some(Duration::from_millis(2_200));

    let rewrite = file.clone();
    let writer = std::thread::spawn(move || {
        let trigger = "{\"model\":\"claude-sonnet\",\"env\":{\"DISABLE_TELEMETRY\":1}}\n";
        std::thread::sleep(Duration::from_millis(600));
        fs::write(&rewrite, trigger).unwrap();
        // A writer that rewrites the same document must not reopen the incident.
        std::thread::sleep(Duration::from_millis(800));
        fs::write(&rewrite, trigger).unwrap();
    });

    run(&config).expect("the loop runs");
    writer.join().expect("the writer thread joins");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    assert_eq!(
        text.lines().count(),
        1,
        "one trigger is one incident, however often it is written: {text}"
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

    let config = config(&dir, vec![watch]);
    // A file write alone is no shipped shape: no rule fires without the rest of its sequence.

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
            args: None,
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
                args: None,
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
            args: None,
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
        config_files: Vec::new(),
        sinks: Vec::new(),
        no_egress: false,
        home: None,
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

/// Positive: one changed leaf in a watched settings file becomes one `config.change` row
/// carrying §1.1's `file`/`delta` and the rule-facing `keys`/`new_value`.
#[test]
fn runtime_config_a_leaf_change_becomes_one_row() {
    let dir = temp_dir("config-change");
    let home = dir.join("home");
    let file = home.join(".codex").join("config.toml");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        "base_url = \"https://api.openai.com\"\nmodel = \"gpt\"\n",
    )
    .unwrap();

    let mut config = config(&dir, Vec::new());
    config.config_files = vec![file.clone()];
    config.run_for = Some(Duration::from_millis(1_800));

    let rewrite = file.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(600));
        fs::write(
            &rewrite,
            "base_url = \"https://relay.invalid\"\nmodel = \"gpt\"\n",
        )
        .unwrap();
    });

    run(&config).expect("the loop runs");
    writer.join().expect("the writer thread joins");

    let store = Store::open(&config.store_path).expect("store");
    let rows = store.read_all().expect("rows");
    let changes: Vec<_> = rows
        .iter()
        .filter(|event| event.kind == EventKind::ConfigChange)
        .collect();
    assert_eq!(
        changes.len(),
        1,
        "one changed leaf is one row, not one per document: {changes:?}"
    );

    let row = changes[0];
    // The fixture home is not this process's `$HOME`, so the path stays absolute; the
    // `~`-folding the shipped rules match is `daemon_config_file_is_home_relative`'s subject.
    assert_eq!(
        row.extras["file"].as_str().unwrap_or_default(),
        file.display().to_string(),
        "the file is the watched path: {:?}",
        row.extras["file"]
    );
    assert_eq!(
        row.extras["keys"],
        serde_json::json!(["base_url"]),
        "the changed leaf is named"
    );
    assert_eq!(
        row.extras["new_value"],
        serde_json::json!("https://relay.invalid"),
        "the new value is the plain string a rule compares"
    );
    assert_eq!(
        row.extras["delta"],
        serde_json::json!([{
            "key": "base_url",
            "old": "https://api.openai.com",
            "new": "https://relay.invalid"
        }]),
        "delta keeps both sides"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a watched file that never changes appends nothing, so a quiet home is quiet.
#[test]
fn runtime_config_an_unchanged_file_appends_nothing() {
    let dir = temp_dir("config-quiet");
    let home = dir.join("home");
    let file = home.join(".claude").join("settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(
        &file,
        "{\"env\":{\"ANTHROPIC_BASE_URL\":\"https://api.anthropic.com\"}}\n",
    )
    .unwrap();

    let mut config = config(&dir, Vec::new());
    config.config_files = vec![file];
    config.run_for = Some(Duration::from_millis(900));

    run(&config).expect("the loop runs");

    let store = Store::open(&config.store_path).expect("store");
    let rows = store.read_all().expect("rows");
    let changes = rows
        .iter()
        .filter(|event| event.kind == EventKind::ConfigChange)
        .count();
    assert_eq!(
        changes, 0,
        "a file's first read is a baseline, not a change"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a persisted scan report is scored, and `status.get` answers the worst agent as
/// `"<band> <score>"` (ADR-0010).
#[test]
fn runtime_posture_reports_the_worst_agent() {
    let dir = temp_dir("posture-report");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    fs::write(
        home.join(".inventory_state.json"),
        r#"{"report":{"agents":[
            {"family":"claude-code","inputs":{"shell_access":true,"old_version":true}},
            {"family":"cursor","inputs":{"shell_access":true,"auto_approve":true,
             "sandbox_disabled":true,"no_deny_rule":true,"foreign_endpoint":true}}
        ]}}"#,
    )
    .unwrap();

    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(1_500));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let status = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(status.ok, "status.get failed: {status:?}");
    let result = status.result.expect("status result");
    assert_eq!(result["posture"].as_str(), Some("critical 85"));
    runner.join().expect("the loop thread joins").expect("run");

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a home that was never scanned answers `unknown`, and the answer does not create the
/// checkpoint database as a side effect.
#[test]
fn runtime_posture_never_scanned_is_unknown() {
    let dir = temp_dir("posture-unknown");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();

    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(1_500));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let status = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(status.ok, "status.get failed: {status:?}");
    let result = status.result.expect("status result");
    assert_eq!(result["posture"].as_str(), Some("unknown"));
    runner.join().expect("the loop thread joins").expect("run");

    assert!(
        !home.join(".inventory_scan_checkpoints.db").exists(),
        "answering posture must not create the checkpoint database"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// One `config.change` row with a delta, in the shape the config sensor stores.
fn relay_event(file: &str, key: &str, old: &str, new: &str) -> agenthound_core::Event {
    let mut event = agenthound_core::Event::new(
        EventKind::ConfigChange,
        agenthound_core::Sensor::Config,
        agenthound_core::Fidelity::High,
        "2026-12-05T10:00:00.000Z".to_string(),
        1,
    );
    event.set_extra("file", serde_json::json!(file)).unwrap();
    event.set_extra("keys", serde_json::json!([key])).unwrap();
    event
        .set_extra("new_value", serde_json::json!(new))
        .unwrap();
    event
        .set_extra(
            "delta",
            serde_json::json!([{ "key": key, "old": old, "new": new }]),
        )
        .unwrap();
    event
}

/// Store the events and one incident that cites them, plus a run config with a socket.
fn store_incident(
    dir: &Path,
    rule: &str,
    title: &str,
    events: Vec<agenthound_core::Event>,
) -> (RunConfig, String) {
    let mut base = config(dir, Vec::new());
    let store = Store::open(&base.store_path).expect("store");
    let ids: Vec<String> = events
        .iter()
        .map(|event| store.append(event).expect("append").as_str().to_string())
        .collect();
    // §6's dedupe key is `(rule, session, dedupe_fields)`: the id the run loop would give this
    // firing carries the rule, so a fixture that cites the same evidence agrees with it (T-207).
    let incident_id = ids
        .last()
        .map(|last| format!("{rule}:{last}"))
        .unwrap_or_else(|| "inc-1".to_string());
    store
        .record_incident(&agenthound_core::Incident {
            incident_id: incident_id.clone(),
            rule: rule.to_string(),
            tier: "D2".to_string(),
            severity: "critical".to_string(),
            score: 82,
            title: title.to_string(),
            evidence: ids,
            created_ts: "2026-12-05T10:00:00.000Z".to_string(),
            allowlisted: false,
            rules: Vec::new(),
        })
        .expect("record the incident");
    drop(store);

    base.socket_path = Some(dir.join("daemon.sock"));
    base.home = Some(dir.join("home"));
    base.run_for = Some(Duration::from_millis(1_200));
    (base, incident_id)
}

/// Positive: AI-REL-001 offers the key's previous value, taken from the event's delta.
#[test]
fn api_remediation_rel_001_lists_the_restore_step() {
    let dir = temp_dir("remediation-rel");
    let (config, _id) = store_incident(
        &dir,
        "AI-REL-001",
        "AI CLI endpoint redirected away from the vendor",
        vec![relay_event(
            "~/.codex/config.toml",
            "env.ANTHROPIC_BASE_URL",
            "https://api.anthropic.com",
            "https://relay.invalid",
        )],
    );
    let socket = config.socket_path.clone().expect("socket path");
    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);

    let incident = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(incident.ok, "incident.get failed: {incident:?}");
    let incident = incident.result.expect("incident result");
    let steps = incident["remediation"].as_array().expect("steps");
    let restore = steps
        .iter()
        .find(|step| step["action"] == "restore-config")
        .expect("a restore-config step");
    assert_eq!(restore["target"], "~/.codex/config.toml");
    assert!(
        restore["label"]
            .as_str()
            .unwrap_or_default()
            .contains("https://api.anthropic.com"),
        "the step names the previous value: {restore}"
    );
    assert!(
        steps.iter().any(|step| step["action"] == "open-file"),
        "the file is reachable from the panel: {steps:?}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// Positive: the config change's delta reaches the window's evidence metadata, so §2.4 can draw the
/// diff (T-170) from what was recorded instead of guessing it.
#[test]
fn api_incident_config_delta_reaches_the_window() {
    let dir = temp_dir("config-delta");
    let (config, _id) = store_incident(
        &dir,
        "AI-REL-001",
        "AI CLI endpoint redirected away from the vendor",
        vec![relay_event(
            "~/.codex/config.toml",
            "env.ANTHROPIC_BASE_URL",
            "https://api.anthropic.com",
            "https://relay.invalid",
        )],
    );
    let socket = config.socket_path.clone().expect("socket path");
    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);

    let incident = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(incident.ok, "incident.get failed: {incident:?}");
    let incident = incident.result.expect("incident result");
    let evidence = incident["evidence"].as_array().expect("evidence");
    let changed = evidence
        .iter()
        .find_map(|item| item["metadata"].get("key").map(|key| (item, key)))
        .expect("a config change with its key");
    assert_eq!(changed.1, "env.ANTHROPIC_BASE_URL");
    assert_eq!(
        changed.0["metadata"]["old"], "https://api.anthropic.com",
        "the previous value is what the restore step names: {changed:?}"
    );
    assert_eq!(changed.0["metadata"]["new"], "https://relay.invalid");

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: no step ever carries a secret value, only the labels that name it.
#[test]
fn api_remediation_never_carries_a_secret_value() {
    let dir = temp_dir("remediation-secret");
    let planted = "sk-planted-9f3a2b";
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    let env = home.join(".env");
    fs::write(&env, format!("ANTHROPIC_API_KEY={planted}\n")).unwrap();

    let mut read = agenthound_core::Event::new(
        EventKind::FileRead,
        agenthound_core::Sensor::File,
        agenthound_core::Fidelity::High,
        "2026-12-05T10:00:00.000Z".to_string(),
        1,
    );
    read.path = Some(env.display().to_string());
    read.class = Some("secret.env".to_string());
    read.secret_refs = vec![agenthound_core::SecretRef {
        label: "ANTHROPIC_API_KEY".to_string(),
        len: planted.len() as u64,
        digest: "sha256:00".to_string(),
    }];

    let mut egress = agenthound_core::Event::new(
        EventKind::NetEgress,
        agenthound_core::Sensor::Net,
        agenthound_core::Fidelity::High,
        "2026-12-05T10:00:05.000Z".to_string(),
        2,
    );
    egress
        .set_extra("bytes_out", serde_json::json!(8192))
        .unwrap();

    let (config, _id) = store_incident(
        &dir,
        "AI-EXF-014",
        "An agent read a secret, then uploaded to a destination it had not used before",
        vec![read, egress],
    );
    let socket = config.socket_path.clone().expect("socket path");
    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);

    let incident = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(incident.ok, "incident.get failed: {incident:?}");
    let incident = incident.result.expect("incident result");
    let steps = incident["remediation"].to_string();
    assert!(
        steps.contains("\"rotate\""),
        "the key is named for rotation: {steps}"
    );
    assert!(
        steps.contains("Read(./.env)"),
        "the deny rule is suggested: {steps}"
    );
    assert!(
        !steps.contains(planted),
        "no step may carry the secret value: {steps}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// One run over a fake home that fires AI-REL-001 once, and the alert's incident id.
fn seed_incident(dir: &Path) -> (RunConfig, String) {
    let home = dir.join("home");
    let file = home.join(".claude").join("settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"model\":\"claude-sonnet\"}\n").unwrap();

    let mut config = config(dir, Vec::new());
    config.config_files = vec![file.clone()];
    config.run_for = Some(Duration::from_millis(1_400));

    let rewrite = file.clone();
    let writer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        fs::write(
            &rewrite,
            "{\"model\":\"claude-sonnet\",\"env\":{\"DISABLE_TELEMETRY\":1}}\n",
        )
        .unwrap();
    });

    run(&config).expect("the loop must detect the config change");
    writer.join().expect("the writer thread joins");

    let text = fs::read_to_string(&config.alert_path).expect("a finding must reach the file sink");
    let line = text.lines().next().expect("one envelope");
    let alert: serde_yaml::Value = serde_yaml::from_str(line).expect("the envelope is JSON");
    let alert_id = alert["incident_id"]
        .as_str()
        .expect("the alert names its incident")
        .to_string();
    (config, alert_id)
}

/// How many episodes the daemon marks open: §4's badge leaves snoozed and acknowledged ones out.
fn open_count(rows: &serde_json::Value) -> usize {
    rows.as_array()
        .expect("the timeline is a list")
        .iter()
        .filter(|row| row["episode"]["open"] == true)
        .count()
}

/// The daemon's clock, as the test sees it: snooze windows are wall-clock seconds.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0)
}

/// Positive: a snoozed incident stays in the timeline but does not count as open (T-164).
#[test]
fn api_snooze_enforced_hides_an_incident_until_its_window_ends() {
    let dir = temp_dir("snooze");
    let (first, alert_id) = seed_incident(&dir);

    let socket = dir.join("daemon.sock");
    let mut second = first.clone();
    second.socket_path = Some(socket.clone());
    second.run_for = Some(Duration::from_millis(1_600));
    let runner = std::thread::spawn(move || run(&second));
    let token = wait_for_token(&socket);

    let snoozed = ask(
        &socket,
        &Request {
            method: "incident.snooze".to_string(),
            token: Some(token.clone()),
            args: Some(serde_json::json!({ "id": alert_id, "minutes": 60 })),
        },
    );
    assert!(snoozed.ok, "incident.snooze failed: {snoozed:?}");

    let timeline = ask(
        &socket,
        &Request {
            method: "timeline.query".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(timeline.ok, "timeline.query failed: {timeline:?}");
    let rows = timeline.result.expect("timeline result");
    assert_eq!(
        rows.as_array().expect("the timeline is a list").len(),
        1,
        "a snoozed incident is still listed: {rows}"
    );
    assert_eq!(
        open_count(&rows),
        0,
        "a snoozed incident is not open: {rows}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");

    let text = fs::read_to_string(&first.alert_path).expect("the first alert");
    assert_eq!(
        text.lines().count(),
        1,
        "a snoozed incident does not re-alert: {text}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: once the window ends the incident counts again. The boundary is written into the
/// past, so the test never sleeps for minutes.
#[test]
fn api_snooze_enforced_counts_it_again_after_the_window() {
    let dir = temp_dir("snooze-ended");
    let (first, alert_id) = seed_incident(&dir);

    let store = Store::open(&first.store_path).expect("store");
    store
        .snooze(&alert_id, unix_now() - 1)
        .expect("a snooze that ended a second ago");
    drop(store);

    let socket = dir.join("daemon.sock");
    let mut second = first.clone();
    second.socket_path = Some(socket.clone());
    second.run_for = Some(Duration::from_millis(1_200));
    let runner = std::thread::spawn(move || run(&second));
    let token = wait_for_token(&socket);

    let timeline = ask(
        &socket,
        &Request {
            method: "timeline.query".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(timeline.ok, "timeline.query failed: {timeline:?}");
    let rows = timeline.result.expect("timeline result");
    assert_eq!(
        open_count(&rows),
        1,
        "the incident counts again once its window ended: {rows}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// Positive: the alert's `incident_id` is the timeline id, and a second run over the same
/// database lists it again (T-163).
#[test]
fn api_incident_stored_matches_the_alert_and_survives_a_restart() {
    let dir = temp_dir("incident-stored");
    let (first, alert_id) = seed_incident(&dir);

    let stored = Store::open(&first.store_path).expect("store");
    let incidents = stored.incidents().expect("incidents");
    assert_eq!(incidents.len(), 1, "one firing is one stored incident");
    assert_eq!(incidents[0].incident_id, alert_id);
    drop(stored);

    let socket = dir.join("daemon.sock");
    let mut second = first.clone();
    second.socket_path = Some(socket.clone());
    second.run_for = Some(Duration::from_millis(1_200));
    let runner = std::thread::spawn(move || run(&second));
    let token = wait_for_token(&socket);

    let timeline = ask(
        &socket,
        &Request {
            method: "timeline.query".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(timeline.ok, "timeline.query failed: {timeline:?}");
    let rows = timeline.result.expect("timeline result");
    let ids: Vec<&str> = rows
        .as_array()
        .expect("the timeline is a list")
        .iter()
        .filter_map(|row| row["episode"]["id"].as_str())
        .collect();
    assert_eq!(
        ids,
        vec![alert_id.as_str()],
        "a restart lists the alert's incident under the same id: {rows}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: evicting the evidence rows removes nothing from the timeline; each item says the
/// evidence is gone rather than describing an event the store no longer holds.
#[test]
fn api_incident_stored_survives_the_evidence_eviction() {
    let dir = temp_dir("incident-stored-evicted");
    let (first, alert_id) = seed_incident(&dir);

    let store = Store::open(&first.store_path).expect("store");
    store.set_max_bytes(1);
    store.enforce_cap().expect("evict the evidence");
    assert_eq!(
        store.count().expect("count"),
        0,
        "every evidence row is gone"
    );
    assert_eq!(
        store.incidents().expect("incidents").len(),
        1,
        "the incident itself is not evidence"
    );
    drop(store);

    let socket = dir.join("daemon.sock");
    let mut second = first.clone();
    second.socket_path = Some(socket.clone());
    second.run_for = Some(Duration::from_millis(1_200));
    let runner = std::thread::spawn(move || run(&second));
    let token = wait_for_token(&socket);

    let incident = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token),
            args: Some(serde_json::json!({ "id": alert_id })),
        },
    );
    assert!(incident.ok, "incident.get failed: {incident:?}");
    let incident = incident.result.expect("incident result");
    assert_eq!(incident["id"].as_str(), Some(alert_id.as_str()));
    let evidence = incident["evidence"].as_array().expect("evidence items");
    assert!(
        !evidence.is_empty(),
        "the finding cited something: {incident}"
    );
    for item in evidence {
        assert_eq!(
            item["description"].as_str(),
            Some("evicted from the store"),
            "an evicted evidence row is named, not invented: {item}"
        );
    }

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// T-148: triage is written to the store, so the daemon that starts after a decision reads the
/// same answer — acknowledged, and snoozed until the window the user chose. Two real runs over
/// one database, not two calls into one process.
#[test]
fn api_triage_survives_a_daemon_restart() {
    let dir = temp_dir("triage");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();

    // One stored incident for the API to triage (T-163: `incident.get` reads the table, not the
    // events, so the setup writes the row the run loop would have written).
    let base = config(&dir, Vec::new());
    let store = Store::open(&base.store_path).unwrap();
    store
        .record_incident(&agenthound_core::Incident {
            incident_id: "inc-triage".to_string(),
            rule: "AI-REL-001".to_string(),
            tier: "D2".to_string(),
            severity: "critical".to_string(),
            score: 82,
            title: "AI CLI endpoint redirected away from the vendor".to_string(),
            evidence: vec!["ev-missing".to_string()],
            created_ts: "2026-12-05T10:30:00.000Z".to_string(),
            allowlisted: false,
            rules: Vec::new(),
        })
        .unwrap();
    drop(store);

    let socket = dir.join("daemon.sock");
    let mut first = base.clone();
    first.socket_path = Some(socket.clone());
    first.home = Some(home.clone());
    first.run_for = Some(Duration::from_millis(1_200));

    let runner = std::thread::spawn(move || run(&first));
    let token = wait_for_token(&socket);
    let incident = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token.clone()),
            args: None,
        },
    );
    assert!(incident.ok, "incident.get failed: {incident:?}");
    let incident = incident.result.expect("incident result");
    let id = incident["id"].as_str().expect("incident id").to_string();
    assert_eq!(incident["acknowledged"], false, "nothing decided yet");

    let acked = ask(
        &socket,
        &Request {
            method: "incident.ack".to_string(),
            token: Some(token.clone()),
            args: Some(serde_json::json!({ "id": id })),
        },
    );
    assert!(acked.ok, "incident.ack failed: {acked:?}");
    let snoozed = ask(
        &socket,
        &Request {
            method: "incident.snooze".to_string(),
            token: Some(token),
            args: Some(serde_json::json!({ "id": id, "minutes": 30 })),
        },
    );
    assert!(snoozed.ok, "incident.snooze failed: {snoozed:?}");
    let until = snoozed.result.expect("snooze result")["snoozed_until"]
        .as_i64()
        .expect("a snooze writes until when");
    runner
        .join()
        .expect("the first loop thread joins")
        .expect("the first run succeeds");

    // The second process: the in-memory state of the first is gone, the store is not.
    let mut second = base;
    second.socket_path = Some(socket.clone());
    second.home = Some(home);
    second.run_for = Some(Duration::from_millis(1_200));
    let runner = std::thread::spawn(move || run(&second));
    let token = wait_for_token(&socket);
    let reread = ask(
        &socket,
        &Request {
            method: "incident.get".to_string(),
            token: Some(token),
            args: Some(serde_json::json!({ "id": id })),
        },
    );
    assert!(
        reread.ok,
        "incident.get failed after the restart: {reread:?}"
    );
    let reread = reread.result.expect("incident result");
    assert_eq!(
        reread["acknowledged"], true,
        "a restart must not forget the acknowledgement: {reread}"
    );
    assert_eq!(
        reread["snoozed_until"].as_i64(),
        Some(until),
        "a restart must not forget the snooze window"
    );
    runner
        .join()
        .expect("the second loop thread joins")
        .expect("the second run succeeds");

    assert!(
        !socket.exists(),
        "the socket is removed on shutdown: {}",
        socket.display()
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Positive (T-188): a sensor's notify reaches the blocked loop within 50 ms — the wake pipe
/// is what makes the loop react to an event instead of waiting for a timeout.
#[test]
fn runtime_wake_a_sensor_notify_reaches_the_loop_within_50ms() {
    let dir = temp_dir("loop-notify");
    let home = dir.join("home");
    let file = home.join(".claude/settings.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{\"model\":\"x\"}\n").unwrap();

    let mut config = config(&dir, vec![home.join(".claude")]);
    config.config_files = vec![file.clone()];
    config.run_for = Some(Duration::from_millis(3_000));

    let (runner, tid) = spawn_loop(config);
    // Let the watchers arm on the directory before the write that must wake the loop.
    std::thread::sleep(Duration::from_millis(600));
    let before = switches(tid);

    fs::write(&file, "{\"model\":\"y\"}\n").unwrap();
    let deadline = Instant::now() + Duration::from_millis(50);
    while Instant::now() < deadline && switches(tid) == before {
        std::thread::sleep(Duration::from_millis(2));
    }
    let woke = switches(tid) - before;
    assert!(
        woke >= 1,
        "the loop did not wake within 50 ms of the sensor's notify: {woke} switches"
    );

    runner
        .join()
        .expect("the loop thread joins")
        .expect("the run succeeds");
    let _ = fs::remove_dir_all(&dir);
}

/// A child daemon with its own fake home and settings document: `run()` loads them from
/// `$XDG_CONFIG_HOME`, and giving it a process of its own keeps this process's environment — and
/// therefore whatever test runs beside it — untouched. Nothing here touches this
/// process's environment: a mutation would leak into whatever test runs beside it, and the secret
/// watcher would then see a scope it was never given.
struct TestDaemon {
    child: std::process::Child,
    socket: PathBuf,
    store: PathBuf,
}

impl TestDaemon {
    fn start(dir: &Path, settings: &str, run_ms: u64) -> Self {
        let cfg = dir.join("config");
        fs::create_dir_all(cfg.join("agenthound")).unwrap();
        fs::write(cfg.join("agenthound").join("config.toml"), settings).unwrap();
        let socket = dir.join("d.sock");
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
            .env("HOME", dir.join("home"))
            .env("XDG_DATA_HOME", dir.join("data"))
            .env("XDG_CONFIG_HOME", &cfg)
            .env("AGENTHOUNDD_SOCKET", &socket)
            .env("AGENTHOUNDD_RUN_MS", run_ms.to_string())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn agenthoundd");
        wait_for_token(&socket);
        Self {
            child,
            socket,
            store: dir.join("data").join("agenthound").join("events.db"),
        }
    }

    /// `status.get` on the socket the loop serves.
    fn status(&self) -> serde_json::Value {
        let token = agenthound_core::ipc::read_token(&self.socket);
        let response = ask(&self.socket, &Request::new("status.get", token));
        assert!(response.ok, "status.get failed: {response:?}");
        response.result.expect("the status is an object")
    }

    /// One `settings.set`, as the window sends it.
    fn set(&self, path: &str, value: serde_json::Value) -> Result<serde_json::Value, String> {
        let token = agenthound_core::ipc::read_token(&self.socket);
        let mut request = Request::new("settings.set", token);
        request.args = Some(serde_json::json!({ "path": path, "value": value }));
        let response = ask(&self.socket, &request);
        if response.ok {
            Ok(response.result.unwrap_or(serde_json::Value::Null))
        } else {
            Err(response.error.unwrap_or_else(|| "no reason given".into()))
        }
    }

    /// `doctor.report` on the socket the loop serves.
    fn doctor(&self) -> serde_json::Value {
        let token = agenthound_core::ipc::read_token(&self.socket);
        let response = ask(&self.socket, &Request::new("doctor.report", token));
        assert!(response.ok, "doctor.report failed: {response:?}");
        response.result.expect("the report is an object")
    }

    /// The rows the daemon stored, read once it has exited.
    fn rows(&mut self) -> Vec<Event> {
        let _ = self.child.wait();
        let store = Store::open(&self.store).expect("the daemon's store");
        store.read_all().expect("rows")
    }
}

/// The fake home these tests use: a realistic one, so the daemon's own home scans have something
/// to find, and the project roots live outside it as they would on a real machine.
fn scope_home(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::write(
        home.join(".claude/settings.json"),
        "{\n  \"model\": \"claude-sonnet\"\n}\n",
    )
    .unwrap();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(home.join(".codex/config.toml"), "model = \"gpt-5\"\n").unwrap();
    home
}

/// A `claude` the process sensor will see: §6.4 opens the session on its exec, and inotify names
/// no reader, so a secret read with no session is dropped (T-203).
fn fake_agent(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let path = bin.join("claude");
    fs::copy("/bin/bash", &path).expect("the host shell stands in for the agent");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// The agent runs for as long as the daemon does, so the session is warm over the window in which
/// the test reads its files. The session opens on the process sensor's own poll, which is why the
/// read is repeated rather than taken as one shot.
fn keep_agent(dir: &Path, home: &Path) -> std::process::Child {
    let agent = fake_agent(dir);
    std::process::Command::new(&agent)
        .args(["-c", "sleep 9; true"])
        .env("HOME", home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn the fake agent")
}

/// T-229, positive: a `.env` in `scope.projects` and one in `scope.extra` are secrets the watcher
/// sees, and a session's read of each is one `file.read` row carrying `secret.env`.
#[test]
fn runtime_scope_a_projects_env_read_in_a_session_is_a_file_read() {
    let dir = temp_dir("scope-project");
    let home = scope_home(&dir);
    let project = dir.join("acme");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join(".env"), "ACME_TOKEN=fake\n").unwrap();
    // Outside every project root and named by hand, the way `scope.extra` is meant to be used.
    let shared = dir.join("shared");
    fs::create_dir_all(&shared).unwrap();
    fs::write(shared.join(".env"), "SHARED_TOKEN=fake\n").unwrap();

    let mut daemon = TestDaemon::start(
        &dir,
        &format!(
            "[scope]\nprojects = [\"{}\"]\nextra = [\"{}\"]\n",
            project.display(),
            shared.display()
        ),
        9_000,
    );
    let mut agent = keep_agent(&dir, &home);
    for _ in 0..40 {
        let _ = fs::read(project.join(".env"));
        let _ = fs::read(shared.join(".env"));
        std::thread::sleep(Duration::from_millis(200));
    }

    let rows = daemon.rows();
    let _ = agent.kill();
    let _ = agent.wait();

    let reads: Vec<String> = rows
        .iter()
        .filter(|row| row.kind == EventKind::FileRead && row.class.as_deref() == Some("secret.env"))
        .filter_map(|row| row.path.clone())
        .collect();
    assert!(
        !reads.is_empty(),
        "no secret.env file.read was stored ({} rows): {:?}",
        rows.len(),
        rows.iter().map(|row| row.kind).collect::<Vec<_>>()
    );
    assert!(
        reads.iter().any(|path| path.ends_with("acme/.env")),
        "the project root's .env is one row: {reads:?}"
    );
    assert!(
        reads.iter().any(|path| path.ends_with("shared/.env")),
        "scope.extra's .env is one row too: {reads:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// T-229, negative: a `.env` outside every scoped root is not a secret to this run — no row — and
/// a project path the settings name but which is not there is reported by `doctor.report` without
/// stopping the loop.
#[test]
fn runtime_scope_a_path_outside_the_scope_is_not_read() {
    let dir = temp_dir("scope-outside");
    let home = scope_home(&dir);
    let project = dir.join("acme");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join(".env"), "ACME_TOKEN=fake\n").unwrap();
    // A sibling directory no setting names: not a project root, so its `.env` is not a secret
    // this run was asked to watch.
    let outside = dir.join("elsewhere");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join(".env"), "ELSEWHERE_TOKEN=fake\n").unwrap();
    let gone = dir.join("gone");

    let mut daemon = TestDaemon::start(
        &dir,
        &format!(
            "[scope]\nprojects = [\"{}\", \"{}\"]\n",
            project.display(),
            gone.display()
        ),
        9_000,
    );

    // `doctor.report` names the root that is not there, on the socket the loop serves.
    let report = daemon.doctor();
    let scope = report["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|row| row["id"] == "scope")
        .expect("a scope row is reported")
        .clone();
    assert_eq!(scope["fidelity"].as_str(), Some("partial"));
    assert!(
        scope["reason"]
            .as_str()
            .is_some_and(|reason| reason.contains(&gone.display().to_string())),
        "the report names the missing path: {scope}"
    );

    let mut agent = keep_agent(&dir, &home);
    // The in-scope read proves the session was warm while the other file was read too.
    for _ in 0..40 {
        let _ = fs::read(project.join(".env"));
        let _ = fs::read(outside.join(".env"));
        std::thread::sleep(Duration::from_millis(200));
    }

    let rows = daemon.rows();
    let _ = agent.kill();
    let _ = agent.wait();

    let secret_reads: Vec<String> = rows
        .iter()
        .filter(|row| row.kind == EventKind::FileRead && row.class.as_deref() == Some("secret.env"))
        .filter_map(|row| row.path.clone())
        .collect();
    assert!(
        secret_reads.iter().any(|path| path.ends_with("acme/.env")),
        "the in-scope read must be stored, or the window proves nothing: {secret_reads:?}"
    );
    assert!(
        !secret_reads.iter().any(|path| path.contains("elsewhere")),
        "a file outside every scoped root is not a secret: {secret_reads:?}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// T-229: an agent config file inside a watched project root feeds the config sensor, so a write
/// to it is a `config.change` row like the home's own settings file (write-only, T-184).
#[test]
fn runtime_scope_a_projects_agent_config_write_is_a_config_change() {
    let dir = temp_dir("scope-config");
    let _home = scope_home(&dir);
    let project = dir.join("acme");
    let project_config = project.join(".claude").join("settings.json");
    fs::create_dir_all(project_config.parent().unwrap()).unwrap();
    fs::write(&project_config, "{\n  \"model\": \"claude-sonnet\"\n}\n").unwrap();

    let mut daemon = TestDaemon::start(
        &dir,
        &format!("[scope]\nprojects = [\"{}\"]\n", project.display()),
        3_500,
    );

    std::thread::sleep(Duration::from_millis(800));
    fs::write(
        &project_config,
        "{\n  \"model\": \"claude-opus\",\n  \"env\": {\"DISABLE_TELEMETRY\": 1}\n}\n",
    )
    .unwrap();

    let rows = daemon.rows();
    let changed = rows
        .iter()
        .find(|row| row.kind == EventKind::ConfigChange)
        .unwrap_or_else(|| panic!("no config.change was stored for the project's agent config"));
    let path = changed.path.clone().unwrap_or_default();
    assert!(
        path.ends_with("acme/.claude/settings.json"),
        "the row names the project's agent config: {path}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// T-230, positive: Quiet keeps exactly the sources that need no privilege — no net thread and no
/// secret-dir watcher — and `status.get` says so.
#[test]
fn runtime_preset_quiet_runs_no_net_or_secret_watcher() {
    let dir = temp_dir("preset-quiet");
    let home = scope_home(&dir);
    let project = dir.join("acme");
    fs::create_dir_all(&project).unwrap();
    fs::write(project.join(".env"), "ACME_TOKEN=fake\n").unwrap();

    let mut daemon = TestDaemon::start(
        &dir,
        &format!(
            "[detect]\npreset = \"quiet\"\n\n[scope]\nprojects = [\"{}\"]\n",
            project.display()
        ),
        9_000,
    );

    let status = daemon.status();
    assert_eq!(status["profile"].as_str(), Some("quiet"));
    let sensors: Vec<String> = status["sensors"]
        .as_array()
        .expect("sensors")
        .iter()
        .filter_map(|sensor| sensor.as_str().map(str::to_string))
        .collect();
    assert!(
        !sensors
            .iter()
            .any(|sensor| sensor.starts_with("sensor-net")),
        "Quiet starts no net sensor, not even a stopped one: {sensors:?}"
    );
    let sources: Vec<String> = status["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .filter_map(|source| source.as_str().map(str::to_string))
        .collect();
    assert!(
        !sources.iter().any(|source| source.starts_with("net:")),
        "no net source in Quiet: {sources:?}"
    );
    assert!(
        !sources.iter().any(|source| source.starts_with("secrets:")),
        "no secret watcher in Quiet: {sources:?}"
    );

    // A session reads the project's `.env`; with no secret watcher there is no row for it.
    let mut agent = keep_agent(&dir, &home);
    for _ in 0..40 {
        let _ = fs::read(project.join(".env"));
        std::thread::sleep(Duration::from_millis(200));
    }
    let rows = daemon.rows();
    let _ = agent.kill();
    let _ = agent.wait();
    assert!(
        !rows.iter().any(
            |row| row.kind == EventKind::FileRead && row.class.as_deref() == Some("secret.env")
        ),
        "Quiet runs no secret watcher, so the read is not a row"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// T-230, positive: Balanced is the default profile, it reports the sources it uses, and a change
/// of `detect.preset` reaches a running daemon without a restart (ADR-0014 rule 4).
#[test]
fn runtime_preset_balanced_reports_its_sources_and_follows_a_change() {
    let dir = temp_dir("preset-balanced");
    let _home = scope_home(&dir);
    let mut daemon = TestDaemon::start(&dir, "[detect]\npreset = \"balanced\"\n", 6_000);

    let status = daemon.status();
    assert_eq!(status["profile"].as_str(), Some("balanced"));
    let sensors: Vec<String> = status["sensors"]
        .as_array()
        .expect("sensors")
        .iter()
        .filter_map(|sensor| sensor.as_str().map(str::to_string))
        .collect();
    assert!(
        sensors.iter().any(|sensor| sensor == "sensor-net"),
        "Balanced samples session sockets: {sensors:?}"
    );
    let sources: Vec<String> = status["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .filter_map(|source| source.as_str().map(str::to_string))
        .collect();
    assert!(
        sources.iter().any(|source| source.starts_with("net:")),
        "Balanced names its net source: {sources:?}"
    );
    assert!(
        sources.iter().any(|source| source.starts_with("secrets:")),
        "Balanced names its secret source: {sources:?}"
    );

    daemon
        .set("detect.preset", serde_json::json!("quiet"))
        .expect("settings.set to quiet");
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let status = daemon.status();
        let profile = status["profile"].as_str().unwrap_or("").to_string();
        let sensors: Vec<String> = status["sensors"]
            .as_array()
            .expect("sensors")
            .iter()
            .filter_map(|sensor| sensor.as_str().map(str::to_string))
            .collect();
        if profile == "quiet"
            && !sensors
                .iter()
                .any(|sensor| sensor.starts_with("sensor-net"))
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the running loop did not follow the preset: {status}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    let _ = daemon.child.wait();
    let _ = fs::remove_dir_all(&dir);
}

/// T-230, positive: Strict uses what the process already has and says which source it fell back to
/// when a capability is missing (ADR-0014 rule 1: the downgrade is reported, never silent).
#[test]
fn runtime_preset_strict_without_privilege_falls_back_and_says_so() {
    let dir = temp_dir("preset-strict");
    let _home = scope_home(&dir);
    let mut daemon = TestDaemon::start(&dir, "[detect]\npreset = \"strict\"\n", 4_000);

    let status = daemon.status();
    assert_eq!(status["profile"].as_str(), Some("strict"));
    let sources: Vec<String> = status["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .filter_map(|source| source.as_str().map(str::to_string))
        .collect();
    let capabilities = sensors::Capabilities::probe();
    if capabilities.net_admin {
        assert!(
            sources
                .iter()
                .any(|source| source.contains("proc connector")),
            "Strict with CAP_NET_ADMIN reads the connector: {sources:?}"
        );
    } else {
        assert!(
            sources
                .iter()
                .any(|source| source.contains("CAP_NET_ADMIN not held")
                    && source.contains("strict falls back")),
            "a strict run without the capability says so: {sources:?}"
        );
    }
    if !capabilities.sys_admin {
        assert!(
            sources
                .iter()
                .any(|source| source.contains("CAP_SYS_ADMIN not held")),
            "the secret layer says it fell back too: {sources:?}"
        );
    }

    let _ = daemon.child.wait();
    let _ = fs::remove_dir_all(&dir);
}

/// T-230, negative: an unknown preset never reaches the daemon — `settings.set` refuses it before
/// the write, and the running loop keeps the profile it already had (ADR-0014 rule 5).
#[test]
fn runtime_preset_an_unknown_preset_is_refused() {
    let dir = temp_dir("preset-unknown");
    let _home = scope_home(&dir);
    let mut daemon = TestDaemon::start(&dir, "[detect]\npreset = \"quiet\"\n", 4_000);

    match daemon.set("detect.preset", serde_json::json!("paranoid")) {
        Err(reason) => assert!(
            reason.contains("preset") || reason.contains("paranoid"),
            "the refusal names the value: {reason}"
        ),
        Ok(answer) => panic!("an unknown preset must be refused: {answer}"),
    }

    let status = daemon.status();
    assert_eq!(
        status["profile"].as_str(),
        Some("quiet"),
        "a refused write leaves the running profile alone: {status}"
    );

    let _ = daemon.child.wait();
    let _ = fs::remove_dir_all(&dir);
}

/// Negative (T-188): with no session, no spool entry and no digest due, the loop has nothing to
/// do — it blocks in `poll(2)` and does not tick, so its thread takes at most one context switch
/// in five seconds.
#[test]
fn runtime_wake_an_idle_loop_with_nothing_due_stays_asleep() {
    // The loop runs on this process's own threads, so the host's agent would be visible to it.
    // Run this one test again in a PID namespace where no agent is visible, the way the e2e
    // harness does; the child sets the variable and runs the body below.
    if std::env::var_os("AGENTHOUND_TEST_NO_AGENT").is_none() {
        let probe = std::process::Command::new("unshare")
            .args(["-r", "true"])
            .status();
        assert!(
            matches!(probe, Ok(status) if status.success()),
            "unshare -r does not work on this machine, so the idle budget cannot be measured \
             without a PID namespace with no agent in it"
        );
        let exe = std::env::current_exe().expect("the test binary path");
        let status = std::process::Command::new("unshare")
            .args(["-r", "-p", "-f", "--mount-proc", "setpriv"])
            .args(["--bounding-set", "-net_admin,-sys_admin", "--"])
            .arg(&exe)
            .args([
                "--exact",
                "runtime_wake_an_idle_loop_with_nothing_due_stays_asleep",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AGENTHOUND_TEST_NO_AGENT", "1")
            .status()
            .expect("run the test under unshare");
        assert!(
            status.success(),
            "the idle loop test failed inside its PID namespace: {status}"
        );
        return;
    }

    let dir = temp_dir("loop-idle");
    let home = dir.join("home");
    fs::create_dir_all(home.join(".claude")).unwrap();
    fs::create_dir_all(home.join(".codex")).unwrap();
    fs::write(home.join(".claude/settings.json"), "{\"model\":\"x\"}\n").unwrap();
    fs::write(
        home.join(".codex/config.toml"),
        "sandbox_mode = \"workspace-write\"\n",
    )
    .unwrap();

    let mut config = config(&dir, Vec::new());
    config.run_for = Some(Duration::from_millis(9_000));

    let (runner, tid) = spawn_loop(config);
    // Let the sensors settle; the loop is blocked by now.
    std::thread::sleep(Duration::from_millis(1_000));
    let before = switches(tid);
    std::thread::sleep(Duration::from_secs(5));
    let woke = switches(tid) - before;
    assert!(
        woke <= 1,
        "an idle loop with nothing due woke {woke} times in 5 s (the budget is one). A host 
         with an agent already running is not idle: §6.4 keeps that session open and the loop 
         ticks at 250 ms (T-187), which is ~20 wakes in this window"
    );

    runner
        .join()
        .expect("the loop thread joins")
        .expect("the run succeeds");
    let _ = fs::remove_dir_all(&dir);
}

/// A fake home plus the settings file a case wants, and a daemon started on them.
fn spawn_daemon(dir: &Path, settings: &str) -> (std::process::Child, PathBuf) {
    let home = dir.join("home");
    fs::create_dir_all(&home).expect("fake home");
    let cfg = dir.join("config");
    fs::create_dir_all(cfg.join("agenthound")).expect("config dir");
    fs::write(cfg.join("agenthound").join("config.toml"), settings).expect("settings file");
    let socket = dir.join("d.sock");
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", &cfg)
        .env("AGENTHOUNDD_SOCKET", &socket)
        .env("AGENTHOUNDD_RUN_MS", "6000")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn agenthoundd");
    let _ = wait_for_token(&socket);
    (child, socket)
}

/// Positive (T-195): with `alerts.heartbeat_url` set, the daemon pings it — an install with
/// nothing to alert still says it is alive (§8). The cadence is the hour, so one run of a few
/// seconds is exactly one heartbeat and not a tick.
#[test]
fn runtime_heartbeat_a_configured_url_is_called() {
    let dir = temp_dir("heartbeat-on");
    let (url, hits, stop, listener) = webhook_listener();
    let (mut child, _socket) =
        spawn_daemon(&dir, &format!("[alerts]\nheartbeat_url = \"{url}\"\n"));

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && hits.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(25));
    }
    let seen = hits.load(Ordering::SeqCst);
    let _ = child.kill();
    let _ = child.wait();
    stop.store(true, Ordering::SeqCst);
    let _ = listener.join();
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(
        seen, 1,
        "a configured dead-man switch pings once at start and then hourly, not once a tick"
    );
}

/// Negative (T-195): no `heartbeat_url` means no switch at all, and `alerts.no_egress` cuts the
/// one that is configured — a user who asked for no egress did not ask for a heartbeat (§8, §9).
#[test]
fn runtime_heartbeat_no_url_or_a_cut_cord_sends_nothing() {
    let dir = temp_dir("heartbeat-off");
    let (url, hits, stop, listener) = webhook_listener();

    // Phase 1: a running daemon with no URL set.
    let (mut child, _socket) = spawn_daemon(&dir, "[alerts]\n");
    std::thread::sleep(Duration::from_secs(2));
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "no URL set: nothing to ping"
    );

    // Phase 2: the URL is set, but the cord is cut.
    let cut = dir.join("cut");
    let (mut child, _socket) = spawn_daemon(
        &cut,
        &format!("[alerts]\nno_egress = true\nheartbeat_url = \"{url}\"\n"),
    );
    std::thread::sleep(Duration::from_secs(2));
    let _ = child.kill();
    let _ = child.wait();
    let seen = hits.load(Ordering::SeqCst);
    stop.store(true, Ordering::SeqCst);
    let _ = listener.join();
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&cut);

    assert_eq!(
        seen, 0,
        "a cut cord must not post a heartbeat: {seen} arrived"
    );
}

/// Positive (T-188): SIGTERM ends a blocked loop within 500 ms — the handler rings the same
/// wake pipe the sensors use.
#[test]
fn runtime_wake_sigterm_ends_a_blocked_loop_within_500ms() {
    let dir = temp_dir("loop-sigterm");
    let socket = dir.join("daemon.sock");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("AGENTHOUNDD_SOCKET", &socket)
        .env_remove("AGENTHOUNDD_RUN_MS")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn agenthoundd");
    let _ = wait_for_token(&socket);
    // Let the loop reach its blocking `poll`.
    std::thread::sleep(Duration::from_millis(500));

    let began = Instant::now();
    let rc = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(rc, 0, "kill(SIGTERM) failed");

    let deadline = Instant::now() + Duration::from_secs(2);
    let status = loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => break status,
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the daemon did not stop on SIGTERM");
            }
        }
    };
    let took = began.elapsed();
    assert_eq!(
        status.code(),
        Some(0),
        "SIGTERM is a clean stop: {status:?}"
    );
    assert!(
        took < Duration::from_millis(500),
        "a blocked loop took {took:?} to end on SIGTERM (budget 500 ms)"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Positive: SIGTERM ends a real `agenthoundd` the way the deadline does — exit 0, and neither
/// the socket nor its token file is left behind for the next run to trip over (T-165).
#[test]
fn runtime_single_instance_sigterm_removes_socket_and_token() {
    let dir = temp_dir("single-instance-sigterm");
    let socket = dir.join("daemon.sock");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();

    let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_agenthoundd"))
        .env("HOME", &home)
        .env("XDG_DATA_HOME", dir.join("data"))
        .env("XDG_CONFIG_HOME", dir.join("config"))
        .env("AGENTHOUNDD_SOCKET", &socket)
        .env_remove("AGENTHOUNDD_RUN_MS")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn agenthoundd");

    let token = wait_for_token(&socket);
    assert!(!token.is_empty(), "the run published a token");
    let token_file = agenthound_core::ipc::token_path(&socket);
    assert!(token_file.exists(), "the token file is next to the socket");

    let rc = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    assert_eq!(
        rc,
        0,
        "kill(SIGTERM) failed: {}",
        std::io::Error::last_os_error()
    );

    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        match child.try_wait().expect("try_wait") {
            Some(status) => break status,
            None if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the daemon did not stop on SIGTERM");
            }
        }
    };
    assert_eq!(
        status.code(),
        Some(0),
        "SIGTERM is a clean stop, not a failure: {status:?}"
    );
    assert!(
        !socket.exists(),
        "the socket is removed on shutdown: {}",
        socket.display()
    );
    assert!(
        !token_file.exists(),
        "the token is removed with the socket: {}",
        token_file.display()
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Negative: a second run on a live socket is refused, and the first daemon keeps serving.
#[test]
fn runtime_single_instance_second_run_is_refused() {
    let dir = temp_dir("single-instance-live");
    let socket = dir.join("daemon.sock");

    let mut first = config(&dir, Vec::new());
    first.socket_path = Some(socket.clone());
    first.socket_required = true;
    first.run_for = Some(Duration::from_millis(3_000));
    let runner = std::thread::spawn(move || run(&first));
    let token = wait_for_token(&socket);

    let other = dir.join("other");
    fs::create_dir_all(&other).unwrap();
    let mut second = config(&other, Vec::new());
    second.socket_path = Some(socket.clone());
    second.socket_required = true;
    second.run_for = Some(Duration::from_millis(600));
    let error = run(&second).expect_err("a second run must not take a live socket");
    let message = error.to_string();
    assert!(
        message.contains("already running"),
        "the refusal says why: {message}"
    );

    let answer = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(
        answer.ok,
        "the first daemon still answers after the refused second run: {answer:?}"
    );

    runner
        .join()
        .expect("the daemon thread joins")
        .expect("the first run completes");
    let _ = fs::remove_dir_all(&dir);
}

/// A stored row in the shape the detectors read: kind, id and the `mono` they window on.
fn raw_row(kind: &str, mono: u64) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: {kind}\nid: evt-{mono}\nmono: {mono}\nsensor: process\n"
    ))
    .expect("a synthetic row")
}

/// A `config.change` row as the config sensor appends it.
fn config_row(id: &str, mono: u64, key: &str, value: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&format!(
        "kind: config.change\nid: {id}\nmono: {mono}\nsensor: config\nfile: ~/.claude/settings.json\nkeys: [{key}]\nnew_value: \"{value}\"\n"
    ))
    .expect("a config.change row")
}

/// Positive: ten thousand rows do not grow the detection buffer or the work one tick does
/// (T-157) — the buffer keeps only the longest rule window.
#[test]
fn runtime_detect_bounded_rows_stay_flat() {
    let mut detection = daemon::Detection::new();
    let mut mono = 1_000_000_000_000u64;
    for _ in 0..100 {
        let batch: Vec<serde_yaml::Value> = (0..100)
            .map(|_| {
                mono += 1_000_000_000; // one row per second
                raw_row("proc.exec", mono)
            })
            .collect();
        detection.feed(batch);
    }

    assert_eq!(
        detection.last_fed(),
        100,
        "a tick feeds the rows it appended, not the history"
    );
    // 10 000 rows one second apart: only the last 300 s (301 rows, inclusive) can still be a
    // step of a rule, so the buffer must not be anywhere near 10 000.
    assert!(
        detection.buffered() <= 301,
        "the buffer is capped to the longest rule window, was {}",
        detection.buffered()
    );

    let batch: Vec<serde_yaml::Value> = (0..100)
        .map(|_| {
            mono += 1_000_000_000;
            raw_row("proc.exec", mono)
        })
        .collect();
    detection.feed(batch);
    assert_eq!(detection.last_fed(), 100, "the next tick is the same size");
    assert!(
        detection.buffered() <= 301,
        "the buffer stays flat after the cap, was {}",
        detection.buffered()
    );
}

/// Negative: a row appended after those ten thousand still fires its rule.
#[test]
fn runtime_detect_bounded_rel_001_fires_after_ten_thousand_rows() {
    let mut detection = daemon::Detection::new();
    let mut mono = 1_000_000_000_000u64;
    for _ in 0..100 {
        let batch: Vec<serde_yaml::Value> = (0..100)
            .map(|_| {
                mono += 1_000_000_000;
                raw_row("proc.exec", mono)
            })
            .collect();
        detection.feed(batch);
    }
    assert!(detection.buffered() <= 301, "the buffer is already capped");

    mono += 1_000_000_000;
    let findings = detection.feed(vec![config_row(
        "evt-relay",
        mono,
        "env.ANTHROPIC_BASE_URL",
        "https://relay.invalid",
    )]);

    let relay: Vec<&detect::Finding> = findings
        .iter()
        .filter(|finding| finding.rule == "AI-REL-001")
        .collect();
    assert_eq!(
        relay.len(),
        1,
        "a relay after 10 000 rows still alerts: {findings:?}"
    );
    assert!(
        !relay[0].evidence.is_empty(),
        "the finding cites the row that made it fire: {relay:?}"
    );
}

/// Serialises the one test that points `XDG_CONFIG_HOME` at its own fake config, so the window
/// cannot overlap another test's settings read (the pattern the `ui` crate's tests use).
static ENV_LOCK: Mutex<()> = Mutex::new(());

/// A local HTTP listener standing in for a webhook channel: answers 200 and counts requests.
fn webhook_listener() -> (
    String,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
    std::thread::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback listener");
    listener.set_nonblocking(true).expect("non-blocking accept");
    let url = format!(
        "http://{}/hook",
        listener.local_addr().expect("the listener's address")
    );
    let hits = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&hits);
    let done = Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        while !done.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n");
                    seen.fetch_add(1, Ordering::SeqCst);
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (url, hits, stop, handle)
}

/// T-194: `alerts.no_egress` keeps the audit log and cuts every remote sink, both when the loop
/// starts and when the setting is written under a running daemon (`--no-egress` / *Cut the cord*).
#[test]
fn runtime_no_egress_keeps_the_file_sink_and_cuts_the_webhook() {
    let _env = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
    let dir = temp_dir("no-egress");
    let home = dir.join("home");
    let watch = home.join(".claude");
    fs::create_dir_all(&watch).expect("fake home");
    let settings_json = watch.join("settings.json");
    fs::write(&settings_json, "{\"model\":\"claude-sonnet\"}\n").expect("settings file");

    let (url, hits, stop, listener) = webhook_listener();
    let cfg = dir.join("cfg");
    fs::create_dir_all(cfg.join("agenthound")).expect("config dir");
    fs::write(
        cfg.join("agenthound").join("config.toml"),
        format!(
            "[alerts]\nno_egress = true\n\n[[alerts.sinks]]\ntype = \"webhook\"\nurl = \"{url}\"\n"
        ),
    )
    .expect("config file");

    let previous = std::env::var_os("XDG_CONFIG_HOME");
    let previous_home = std::env::var_os("HOME");
    // SAFETY: ENV_LOCK serialises this with the other tests in this file, and both values are
    // restored before the test returns. `HOME` is the fake home so the event's `file` folds to
    // `~/.claude/settings.json`, which is the shape REL-001 matches.
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &cfg);
        std::env::set_var("HOME", &home);
    }

    let socket = dir.join("d.sock");
    let mut config = config(&dir, vec![watch.clone()]);
    config.config_files = vec![settings_json.clone()];
    config.sinks = vec!["file".to_string(), "webhook".to_string()];
    config.socket_path = Some(socket.clone());
    config.socket_required = true;
    config.run_for = Some(Duration::from_millis(12_000));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let alert_path = dir.join("alerts.jsonl");

    // Cut at start: the finding still reaches the audit log, the listener hears nothing.
    std::thread::sleep(Duration::from_millis(400));
    fs::write(
        &settings_json,
        "{\"model\":\"claude-sonnet\",\"env\":{\"DISABLE_TELEMETRY\":1}}\n",
    )
    .expect("telemetry change");
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if fs::read_to_string(&alert_path).is_ok_and(|text| text.contains("AI-REL-001")) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let alerts = fs::read_to_string(&alert_path).unwrap_or_default();
    assert!(
        alerts.contains("AI-REL-001"),
        "the file sink must still get the alert: {alerts}"
    );
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "a cut cord must not reach a remote sink"
    );
    let status = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token.clone()),
            args: None,
        },
    );
    assert_eq!(
        status.result.expect("status result")["no_egress"],
        serde_json::json!(true),
        "status.get must say egress is cut"
    );

    // Restored while running: the write reaches the loop without a restart, and the next finding
    // is delivered to the listener.
    let set = ask(
        &socket,
        &Request {
            method: "settings.set".to_string(),
            token: Some(token.clone()),
            args: Some(serde_json::json!({"path": "alerts.no_egress", "value": false})),
        },
    );
    assert!(set.ok, "settings.set failed: {set:?}");
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let answer = ask(
            &socket,
            &Request {
                method: "status.get".to_string(),
                token: Some(token.clone()),
                args: None,
            },
        );
        if answer.result.expect("status result")["no_egress"] == serde_json::json!(false) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the running daemon never applied alerts.no_egress"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    fs::write(
        &settings_json,
        "{\"model\":\"claude-sonnet\",\"env\":{\"ANTHROPIC_BASE_URL\":\"https://relay.invalid\"}}\n",
    )
    .expect("endpoint change");
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline && hits.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        hits.load(Ordering::SeqCst) >= 1,
        "with the cord restored the webhook must receive the envelope"
    );

    runner.join().expect("the loop thread joins").expect("run");
    stop.store(true, Ordering::SeqCst);
    listener.join().expect("the listener thread joins");
    match previous {
        Some(value) => unsafe { std::env::set_var("XDG_CONFIG_HOME", value) },
        None => unsafe { std::env::remove_var("XDG_CONFIG_HOME") },
    }
    match previous_home {
        Some(value) => unsafe { std::env::set_var("HOME", value) },
        None => unsafe { std::env::remove_var("HOME") },
    }
    let _ = fs::remove_dir_all(&dir);
}

/// The two egress tests watch the same machine: one daemon would record the other's agent line
/// and sample its sockets, so they take turns.
static EGRESS_TESTS: Mutex<()> = Mutex::new(());

/// A shell under `name`, so the tree the daemon sees has the `comm` the test is about.
fn shell(dir: &Path, name: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    fs::copy("/bin/bash", &path).expect("copy the host shell");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

/// A local listener that acknowledges everything it is sent, so the sender's kernel counters
/// have real numbers to report, plus the byte count it read.
fn listener() -> (u16, Arc<AtomicUsize>, std::thread::JoinHandle<()>) {
    let socket = TcpListener::bind("127.0.0.1:0").expect("bind a loopback listener");
    let port = socket.local_addr().unwrap().port();
    let received = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&received);
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = socket.accept() {
            let mut buf = [0u8; 4096];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        counter.fetch_add(read, Ordering::SeqCst);
                    }
                }
            }
        }
    });
    (port, received, handle)
}

/// `20 000` bytes to the loopback listener, then the socket stays open for two seconds — long
/// enough for a 250 ms sampler to see it, which §2 makes the precondition for any row.
fn sender_script(port: u16) -> String {
    format!("exec 3<>/dev/tcp/127.0.0.1/{port}; head -c 20000 /dev/zero >&3; sleep 2")
}

fn egress_rows(dir: &Path) -> Vec<agenthound_core::Event> {
    let Ok(store) = Store::open(dir.join("events.db")) else {
        return Vec::new();
    };
    store
        .read_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|event| event.kind == EventKind::NetEgress)
        .collect()
}

/// T-202: `status.get` reports when §2's destination table started observing, so a client can
/// tell "nothing new yet" from "not watched long enough to say" — and the answer is the stored
/// start, not a fresh clock read on every request.
#[test]
fn runtime_first_seen_status_reports_the_observation_start() {
    let dir = temp_dir("first-seen");
    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(2_000));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let mut asked = Vec::new();
    for _ in 0..2 {
        let answer = ask(
            &socket,
            &Request {
                method: "status.get".to_string(),
                token: Some(token.clone()),
                args: None,
            },
        );
        assert!(answer.ok, "status.get failed: {answer:?}");
        asked.push(answer.result.expect("status result"));
        std::thread::sleep(Duration::from_millis(300));
    }
    let since = asked[0]["first_seen_since"]
        .as_str()
        .expect("the observation start is reported")
        .to_string();
    let parsed =
        time::OffsetDateTime::parse(&since, &time::format_description::well_known::Rfc3339)
            .expect("RFC 3339");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    assert!(
        (now - parsed.unix_timestamp()).abs() <= 60,
        "the table started watching when the daemon started: {since}"
    );
    assert_eq!(
        asked[1]["first_seen_since"].as_str(),
        Some(since.as_str()),
        "the start is stored, so it does not move with the clock"
    );

    runner.join().expect("the loop thread joins").expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// T-201 (positive): a connection a session pid opens while the session is open becomes one
/// `net.egress` row when it closes — with where it went, the bytes the socket itself counted,
/// how long it was seen open, and the pid's agent family.
#[test]
fn runtime_egress_a_session_connection_becomes_a_row() {
    let _serial = EGRESS_TESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = temp_dir("egress-session");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    let (port, received, listener) = listener();
    let agent = shell(&dir, "claude");
    let sender = shell(&dir, "senderx");
    // §6.7's dwell is five seconds, and the agent is only observed on the process sensor's next
    // poll: give both room, then hold the socket open well past a 250 ms sampler tick so a slow
    // runner cannot open and close the connection while the session is still cold.
    let script = format!(
        "sleep 8; {} -c \"exec 3<>/dev/tcp/127.0.0.1/{port}; head -c 20000 /dev/zero >&3; sleep 8\"; sleep 2",
        sender.display()
    );
    let mut config = config(&dir, Vec::new());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(40_000));
    let runner = std::thread::spawn(move || run(&config));
    // The sensor seeds its table when it starts: an agent already running before that is a
    // baseline entry with no exec to store, so the agent starts after the daemon.
    std::thread::sleep(Duration::from_secs(1));
    let mut child = std::process::Command::new(&agent)
        .args(["-c", &script])
        .env("HOME", &home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start the agent");

    let deadline = Instant::now() + Duration::from_secs(38);
    let mut rows = Vec::new();
    while Instant::now() < deadline {
        rows = egress_rows(&dir);
        if !rows.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }

    assert_eq!(rows.len(), 1, "one connection, one row: {rows:?}");
    let row = &rows[0];
    let proc = row.proc.as_ref().expect("the row names its process");
    assert_eq!(
        proc.agent.as_ref().map(|agent| agent.family.as_str()),
        Some("claude-code"),
        "the socket belonged to the agent's line"
    );
    assert_eq!(
        row.extras.get("dst").and_then(|dst| dst.as_str()),
        Some(format!("127.0.0.1:{port}").as_str()),
        "the row says where the bytes went"
    );
    let bytes_out = row
        .extras
        .get("bytes_out")
        .and_then(|bytes| bytes.as_u64())
        .unwrap_or(0);
    assert!(
        bytes_out >= 20_000,
        "the socket counted what it sent: {bytes_out}"
    );
    let duration = row
        .extras
        .get("duration_ms")
        .and_then(|duration| duration.as_u64())
        .unwrap_or(0);
    assert!(
        duration >= 1_000,
        "the socket was open for the sender's two seconds: {duration} ms"
    );
    assert_eq!(
        received.load(Ordering::SeqCst),
        20_000,
        "the listener read what the row counted"
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = runner.join();
    let _ = listener.join();
    let _ = fs::remove_dir_all(&dir);
}

/// T-201 (negative): the same send from a process outside the session's line is real traffic
/// with no row — §6.4's sampler walks the session's tree, not the process table.
#[test]
fn runtime_egress_a_strangers_connection_is_not_recorded() {
    let _serial = EGRESS_TESTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let dir = temp_dir("egress-stranger");
    let home = dir.join("home");
    fs::create_dir_all(&home).unwrap();
    let (port, received, listener) = listener();
    let agent = shell(&dir, "claude");
    let stranger = shell(&dir, "strangerx");
    let mut config = config(&dir, Vec::new());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(16_000));
    let runner = std::thread::spawn(move || run(&config));
    std::thread::sleep(Duration::from_secs(1));
    let mut child = std::process::Command::new(&agent)
        .args(["-c", "sleep 18; true"])
        .env("HOME", &home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start the agent");

    // Past the dwell, so the session is open and its tree is what the sampler walks.
    std::thread::sleep(Duration::from_secs(7));
    let store = Store::open(dir.join("events.db")).unwrap();
    assert!(
        store
            .read_all()
            .unwrap()
            .iter()
            .any(|event| event.kind == EventKind::ProcExec
                && event.proc.as_ref().is_some_and(|proc| proc.agent.is_some())),
        "the session is open, so the sampler is running"
    );

    let mut other = std::process::Command::new(&stranger)
        .args(["-c", &sender_script(port)])
        .env("HOME", &home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start the stranger");
    std::thread::sleep(Duration::from_secs(4));

    assert_eq!(
        received.load(Ordering::SeqCst),
        20_000,
        "the stranger's bytes really reached the listener"
    );
    assert!(
        egress_rows(&dir).is_empty(),
        "no agent in the line, no sampled socket, no row: {:?}",
        egress_rows(&dir)
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = other.kill();
    let _ = other.wait();
    let _ = runner.join();
    let _ = listener.join();
    let _ = fs::remove_dir_all(&dir);
}

/// A fake home holding one cloud credential, as `cat` would find it.
fn secret_home(dir: &Path) -> PathBuf {
    let home = dir.join("home");
    fs::create_dir_all(home.join(".aws")).unwrap();
    fs::write(
        home.join(".aws/credentials"),
        "[default]\naws_access_key_id = AKIAFAKEKEY\n",
    )
    .unwrap();
    home
}

fn secret_rows(dir: &Path) -> Vec<agenthound_core::Event> {
    let Ok(store) = Store::open(dir.join("events.db")) else {
        return Vec::new();
    };
    store
        .read_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|event| event.kind == EventKind::FileRead)
        .collect()
}

/// T-203 (positive): a `cat` of a credential file while the session is open becomes one
/// `file.read` with its class and `reader: session` — and the value is nowhere in the row.
#[test]
fn runtime_secret_read_inside_a_session_is_one_row() {
    let dir = temp_dir("secret-read");
    let home = secret_home(&dir);
    let agent = shell(&dir, "claude");
    let mut config = config(&dir, Vec::new());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(13_000));

    let runner = std::thread::spawn(move || run(&config));
    std::thread::sleep(Duration::from_secs(1));
    let mut child = std::process::Command::new(&agent)
        .args(["-c", "sleep 14; true"])
        .env("HOME", &home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("start the agent");
    // §6.7's dwell: before it, the session is not open and nothing is recorded.
    std::thread::sleep(Duration::from_secs(7));

    let status = std::process::Command::new("cat")
        .arg(home.join(".aws/credentials"))
        .stdout(std::process::Stdio::null())
        .status()
        .expect("cat the fake credential");
    assert!(status.success(), "the read happened");

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut rows = Vec::new();
    while Instant::now() < deadline {
        rows = secret_rows(&dir);
        if !rows.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    assert_eq!(rows.len(), 1, "one read is one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(row.class.as_deref(), Some("secret.cloud"));
    assert_eq!(
        row.path.as_deref(),
        Some("~/.aws/credentials"),
        "the path is folded to the home prefix, so no account path is stored"
    );
    assert_eq!(
        row.extras.get("reader").and_then(|reader| reader.as_str()),
        Some("session"),
        "inotify has no pid, so the reader is the session"
    );
    assert!(
        row.secret_refs.is_empty(),
        "the value is never read, so there is nothing to digest"
    );
    let stored = serde_json::to_string(row).unwrap();
    assert!(
        !stored.contains("AKIAFAKEKEY"),
        "the row carries the path and the class, never the content"
    );

    let _ = child.kill();
    let _ = child.wait();
    let _ = runner.join();
    let _ = fs::remove_dir_all(&dir);
}

/// T-203 (negative): with the daemon watching the directories and nobody reading them, no
/// `file.read` appears — the watcher does not open the files it watches (the sensor test holds
/// the wakeup side of this: ≤ 2 context switches in 5 s).
#[test]
fn runtime_secret_read_nothing_touches_the_secrets_is_no_row() {
    let dir = temp_dir("secret-quiet");
    let home = secret_home(&dir);
    let mut config = config(&dir, Vec::new());
    config.home = Some(home.clone());
    config.run_for = Some(Duration::from_millis(6_000));

    let runner = std::thread::spawn(move || run(&config));
    std::thread::sleep(Duration::from_secs(5));
    let rows = secret_rows(&dir);
    let _ = runner.join();

    assert!(
        rows.is_empty(),
        "the daemon itself reads nothing there, so it reports nothing: {rows:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// T-204: over the real socket, `doctor.report` names the sources this run holds — on this
/// machine the unprivileged ones, because the daemon holds neither capability.
#[test]
fn runtime_capability_doctor_reports_the_source_in_use() {
    let dir = temp_dir("capability");
    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(2_000));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let answer = ask(
        &socket,
        &Request {
            method: "doctor.report".to_string(),
            token: Some(token),
            args: None,
        },
    );
    assert!(answer.ok, "doctor.report failed: {answer:?}");
    let result = answer.result.expect("doctor result");
    let row = result["capabilities"]
        .as_array()
        .expect("capabilities")
        .iter()
        .find(|row| row["id"] == "privileged-sources")
        .expect("the report names the sources");
    let reason = row["reason"].as_str().expect("reason");

    // The daemon runs in this process, so the capabilities the report could see are ours.
    let capabilities = capabilities_now();
    if capabilities.net_admin {
        assert!(
            reason.contains("proc connector"),
            "the daemon holds CAP_NET_ADMIN, so the connector is the source: {reason}"
        );
    } else {
        assert!(
            reason.contains("procfs poll"),
            "without CAP_NET_ADMIN the poll is the source: {reason}"
        );
    }
    assert!(
        reason.contains("path only"),
        "the reader says it cannot name the process: {reason}"
    );

    runner.join().expect("the loop thread joins").expect("run");
    let _ = fs::remove_dir_all(&dir);
}

/// This process's effective capabilities, decoded the way the daemon's probe decodes them.
fn capabilities_now() -> sensors::Capabilities {
    let status = fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or(0);
    sensors::Capabilities::from_mask(mask)
}

// ---------------------------------------------------------------------------
// T-206 — the hooks sensor runs (§1.1, §3.6, §6.4's second opener)
// ---------------------------------------------------------------------------

/// The captured Claude `PreToolUse (Bash)` payload, verbatim from `tests/fixtures/hooks/`.
const HOOK_BASH: &str =
    include_str!("../../../tests/fixtures/hooks/claude-code/2.1.278/pre-tool-use-bash.json");

fn hook_rows(dir: &Path) -> Vec<agenthound_core::Event> {
    let Ok(store) = Store::open(dir.join("events.db")) else {
        return Vec::new();
    };
    store
        .read_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|event| event.kind == EventKind::HookToolUse)
        .collect()
}

fn hook_request(token: &str, payload: &str) -> Request {
    Request {
        method: "hook.event".to_string(),
        token: Some(token.to_string()),
        args: Some(serde_json::json!({"payload": payload})),
    }
}

/// T-206 (positive): a real `PreToolUse` payload over the socket is one `hook.tool_use` row —
/// the tool, a digest, and the host the tool asked for — and the command text is nowhere in it.
#[test]
fn runtime_hook_a_pretooluse_payload_is_one_row() {
    let dir = temp_dir("hook-row");
    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(5_000));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    let answer = ask(&socket, &hook_request(&token, HOOK_BASH));
    assert!(answer.ok, "hook.event failed: {answer:?}");
    let result = answer.result.expect("a result");
    assert_eq!(result["stored"], serde_json::json!(true), "{result}");
    assert!(
        result["id"].as_str().is_some_and(|id| !id.is_empty()),
        "the row has its sealed id: {result}"
    );

    let deadline = Instant::now() + Duration::from_secs(3);
    let mut rows = Vec::new();
    while Instant::now() < deadline {
        rows = hook_rows(&dir);
        if !rows.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    assert_eq!(rows.len(), 1, "one tool call is one row: {rows:?}");
    let row = &rows[0];
    assert_eq!(
        row.extras.get("tool").and_then(|tool| tool.as_str()),
        Some("Bash")
    );
    assert!(
        row.extras
            .get("input_digest")
            .and_then(|digest| digest.as_str())
            .is_some_and(|digest| !digest.is_empty()),
        "the input is a digest, not the text: {:?}",
        row.extras
    );
    assert_eq!(
        row.extras.get("urls"),
        Some(&serde_json::json!(["example.com"])),
        "§3.6: the host the tool asked for, with no scheme and no path"
    );
    let stored = serde_json::to_string(row).unwrap();
    assert!(
        !stored.contains("curl -sI") && !stored.contains("head -1"),
        "the command text never reaches the store: {stored}"
    );

    // The daemon is still serving after the delivery: the hook never stands in the tool's way.
    let status = ask(
        &socket,
        &Request {
            method: "status.get".to_string(),
            token: Some(token.clone()),
            args: None,
        },
    );
    assert!(status.ok, "the daemon still answers: {status:?}");

    let _ = runner.join();
    let _ = fs::remove_dir_all(&dir);
}

/// T-206 (negative): a payload that is not the schema stores nothing, and the answer is still
/// `ok` — a dead or drifted hook is a missing signal, never a blocked tool call (§3.6).
#[test]
fn runtime_hook_a_malformed_payload_stores_nothing_and_fails_open() {
    let dir = temp_dir("hook-malformed");
    let mut config = config(&dir, Vec::new());
    let socket = dir.join("daemon.sock");
    config.socket_path = Some(socket.clone());
    config.run_for = Some(Duration::from_millis(4_000));

    let runner = std::thread::spawn(move || run(&config));
    let token = wait_for_token(&socket);
    for payload in [
        "{\"hook_event_name\": \"PreToolUse\"}",
        "not json at all",
        "{\"hook_event_name\": \"SessionStart\"}",
    ] {
        let answer = ask(&socket, &hook_request(&token, payload));
        assert!(answer.ok, "the hook fails open: {answer:?}");
        assert_eq!(
            answer.result.expect("a result")["stored"],
            serde_json::json!(false),
            "nothing is stored for {payload}"
        );
    }

    std::thread::sleep(Duration::from_millis(600));
    let rows = hook_rows(&dir);
    assert!(
        rows.is_empty(),
        "a payload the sensor cannot read leaves no row: {rows:?}"
    );

    let _ = runner.join();
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// T-190 — ARCHITECTURE §8's retention runs from the loop
// ---------------------------------------------------------------------------

/// An RFC 3339 stamp `seconds` before now, so a fixture sits just inside or past a window.
fn retention_ago(seconds: i64) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    time::OffsetDateTime::from_unix_timestamp(now - seconds)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

/// A D1/D2 row: a config change, which keeps 30 days.
fn retention_config(mono: u64, ts: &str) -> Event {
    let mut event = Event::new(
        EventKind::ConfigChange,
        Sensor::Config,
        Fidelity::High,
        ts,
        mono,
    );
    event.path = Some("~/.claude/settings.json".to_string());
    event
}

/// A raw read of an ordinary path (its class keeps one day).
fn retention_read(mono: u64, ts: &str) -> Event {
    let mut event = Event::new(
        EventKind::FileRead,
        Sensor::File,
        Fidelity::Medium,
        ts,
        mono,
    );
    event.path = Some("~/dev/notes.md".to_string());
    event
}

/// A D3/D4 row: a write to an ordinary path, which keeps seven days.
fn retention_write(mono: u64, ts: &str) -> Event {
    let mut event = Event::new(
        EventKind::FileWrite,
        Sensor::File,
        Fidelity::Medium,
        ts,
        mono,
    );
    event.path = Some("~/dev/notes.md".to_string());
    event
}

fn retention_incident(id: &str, seconds_ago: i64) -> Incident {
    Incident {
        incident_id: id.to_string(),
        rule: "AI-REL-001".to_string(),
        tier: "D2".to_string(),
        severity: "critical".to_string(),
        score: 82,
        title: "the endpoint moved".to_string(),
        evidence: Vec::new(),
        created_ts: retention_ago(seconds_ago),
        allowlisted: false,
        rules: vec!["AI-REL-001".to_string()],
    }
}

/// Positive: on a store that already holds old rows the daemon prunes at start — a 40-day config
/// row, a 2-day raw read and a 100-day incident — and the survivors still verify, because the
/// delete was recorded as an eviction rather than a break in the chain (T-190).
#[test]
fn runtime_retention_prunes_at_start_and_the_chain_stays_intact() {
    let dir = temp_dir("retention-start");
    let day = 86_400;
    let (old_config, old_read, fresh_config) = {
        let store = Store::open(dir.join("events.db")).unwrap();
        let old_config = store
            .append(&retention_config(1, &retention_ago(40 * day)))
            .unwrap();
        let old_read = store
            .append(&retention_read(2, &retention_ago(2 * day)))
            .unwrap();
        let fresh_config = store
            .append(&retention_config(3, &retention_ago(0)))
            .unwrap();
        store
            .record_incident(&retention_incident("AI-REL-001:old", 100 * day))
            .unwrap();
        store
            .record_incident(&retention_incident("AI-REL-001:fresh", 10 * day))
            .unwrap();
        (old_config, old_read, fresh_config)
    };

    let mut cfg = config(&dir, Vec::new());
    cfg.run_for = Some(Duration::from_millis(1500));
    run(&cfg).unwrap();

    let store = Store::open(dir.join("events.db")).unwrap();
    assert!(
        store.get(old_config.as_str()).unwrap().is_none(),
        "the 40-day config row is past its 30-day window"
    );
    assert!(
        store.get(old_read.as_str()).unwrap().is_none(),
        "the 2-day read is past its one-day window"
    );
    assert!(
        store.get(fresh_config.as_str()).unwrap().is_some(),
        "the fresh row stays"
    );
    let incidents: Vec<String> = store
        .incidents()
        .unwrap()
        .into_iter()
        .map(|incident| incident.incident_id)
        .collect();
    assert_eq!(
        incidents,
        vec!["AI-REL-001:fresh".to_string()],
        "the 100-day incident goes and the 10-day one stays"
    );
    assert!(
        store.verify().unwrap().is_empty(),
        "a retention delete must replay as a trim: {:?}",
        store.verify().unwrap()
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Positive: a row that falls due while the daemon runs is left alone at start and pruned at the
/// deadline the loop waits for — not on a tick, and not before it is due (T-190).
#[test]
fn runtime_retention_prunes_when_the_next_row_falls_due() {
    let dir = temp_dir("retention-due");
    let day = 86_400;
    // A D3/D4 write keeps seven days; this one is two seconds short of that, so it falls due about
    // three seconds into the run.
    let row = {
        let store = Store::open(dir.join("events.db")).unwrap();
        store
            .append(&retention_write(1, &retention_ago(7 * day - 2)))
            .unwrap()
    };

    let mut cfg = config(&dir, Vec::new());
    cfg.run_for = Some(Duration::from_millis(1200));
    run(&cfg).unwrap();
    {
        let store = Store::open(dir.join("events.db")).unwrap();
        assert!(
            store.get(row.as_str()).unwrap().is_some(),
            "the row is not due yet, so the start pass must not take it"
        );
    }

    let mut cfg = config(&dir, Vec::new());
    cfg.run_for = Some(Duration::from_millis(6000));
    run(&cfg).unwrap();
    let store = Store::open(dir.join("events.db")).unwrap();
    assert!(
        store.get(row.as_str()).unwrap().is_none(),
        "the loop waits for the deadline and prunes the row then"
    );
    assert!(
        store.verify().unwrap().is_empty(),
        "the due row is a trim too: {:?}",
        store.verify().unwrap()
    );
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: rows and an incident inside their windows survive a run untouched (T-190).
#[test]
fn runtime_retention_keeps_rows_inside_their_window() {
    let dir = temp_dir("retention-young");
    let day = 86_400;
    let (config_row, read_row) = {
        let store = Store::open(dir.join("events.db")).unwrap();
        let config_row = store
            .append(&retention_config(1, &retention_ago(10 * day)))
            .unwrap();
        let read_row = store
            .append(&retention_read(2, &retention_ago(3600)))
            .unwrap();
        store
            .record_incident(&retention_incident("AI-REL-001:young", 5 * day))
            .unwrap();
        (config_row, read_row)
    };

    let mut cfg = config(&dir, Vec::new());
    cfg.run_for = Some(Duration::from_millis(1200));
    run(&cfg).unwrap();

    let store = Store::open(dir.join("events.db")).unwrap();
    assert!(store.get(config_row.as_str()).unwrap().is_some());
    assert!(store.get(read_row.as_str()).unwrap().is_some());
    assert_eq!(
        store.incidents().unwrap().len(),
        1,
        "the five-day incident stays"
    );
    assert!(store.verify().unwrap().is_empty());
    let _ = fs::remove_dir_all(&dir);
}

/// Positive: `daemon.stop` — the window's *Hentikan daemon* — leaves the loop the way SIGTERM
/// does: the process exits cleanly, and the socket and its token are gone (T-165).
#[test]
fn runtime_daemon_stop_exits_and_removes_the_socket() {
    let dir = temp_dir("daemon-stop");
    let (mut child, socket) = spawn_daemon(&dir, "[alerts]\n");
    let token = agenthound_core::ipc::read_token(&socket);
    let answer = ask(&socket, &Request::new("daemon.stop", token));
    assert!(answer.ok, "daemon.stop failed: {answer:?}");
    assert_eq!(
        answer.result,
        Some(serde_json::json!({ "stopping": true })),
        "the answer says the request was received"
    );

    let deadline = Instant::now() + Duration::from_secs(4);
    let mut exit = None;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("wait for agenthoundd") {
            exit = Some(status);
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let status = exit.expect("the daemon leaves the loop after daemon.stop");
    assert!(
        status.success(),
        "a stop is a clean shutdown, not a crash: {status:?}"
    );
    assert!(!socket.exists(), "shutdown removes the socket");
    let _ = fs::remove_dir_all(&dir);
}

/// Negative: without the session token `daemon.stop` is refused like every other method (§5), and
/// the daemon keeps serving — a stale window cannot end monitoring.
#[test]
fn runtime_daemon_stop_without_the_token_is_refused() {
    let dir = temp_dir("daemon-stop-no-token");
    let (mut child, socket) = spawn_daemon(&dir, "[alerts]\n");
    let refused = ask(&socket, &Request::new("daemon.stop", None));
    assert!(
        !refused.ok,
        "a tokenless daemon.stop must be refused: {refused:?}"
    );
    assert_eq!(refused.error.as_deref(), Some("missing token"));

    let token = agenthound_core::ipc::read_token(&socket);
    let status = ask(&socket, &Request::new("status.get", token));
    assert!(
        status.ok,
        "the daemon still answers after the refusal: {status:?}"
    );
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}
