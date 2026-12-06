//! The app's socket client: the same unix socket and methods the CLI uses
//! (`docs/desktop.md` §5) — no GUI-only method, no separate protocol.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use agenthound_core::ipc::{Request, Response, read_token};
use serde_json::Value;

use crate::types::{DaemonState, Status};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// No socket at the path: the daemon is not running.
    Unreachable(String),
    /// The daemon answered and refused (missing or invalid token, unknown method).
    Refused(String),
    /// The daemon answered something this client cannot parse.
    Protocol(String),
}

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(reason) => write!(f, "daemon unreachable: {reason}"),
            Self::Refused(reason) => write!(f, "daemon refused: {reason}"),
            Self::Protocol(reason) => write!(f, "protocol error: {reason}"),
        }
    }
}

impl std::error::Error for ClientError {}

/// A client for one socket. The token is read from `<socket>.token` (written `0600` by the
/// daemon) unless it was supplied explicitly, which is how tests pin it.
pub struct DaemonClient {
    socket: PathBuf,
    token: Option<String>,
}

impl DaemonClient {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
            token: None,
        }
    }

    pub fn with_token(socket: impl Into<PathBuf>, token: impl Into<String>) -> Self {
        Self {
            socket: socket.into(),
            token: Some(token.into()),
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    fn token(&self) -> Option<String> {
        self.token.clone().or_else(|| read_token(&self.socket))
    }

    /// One request/response round trip, exactly the CLI's protocol.
    pub fn request(&self, method: &str) -> Result<Value, ClientError> {
        self.request_with_args(method, Value::Null)
    }

    /// The same round trip with §5's method arguments (`settings.set`, `sinks.test`, …). `Null`
    /// means "no arguments", the shape `daemon_request` sends today.
    pub fn request_with_args(&self, method: &str, args: Value) -> Result<Value, ClientError> {
        let mut stream = UnixStream::connect(&self.socket).map_err(|error| {
            ClientError::Unreachable(format!("{}: {error}", self.socket.display()))
        })?;
        let mut request = Request::new(method, self.token());
        if !args.is_null() {
            request.args = Some(args);
        }
        let line = serde_json::to_string(&request)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        stream
            .write_all(line.as_bytes())
            .and_then(|()| stream.write_all(b"\n"))
            .map_err(|error| ClientError::Unreachable(error.to_string()))?;

        let mut buf = Vec::new();
        let mut byte = [0u8; 1];
        loop {
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    if byte[0] == b'\n' {
                        break;
                    }
                    buf.push(byte[0]);
                }
                Err(error) => return Err(ClientError::Unreachable(error.to_string())),
            }
        }
        let response: Response = serde_json::from_slice(&buf)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        if !response.ok {
            return Err(ClientError::Refused(
                response.error.unwrap_or_else(|| "no reason given".into()),
            ));
        }
        response
            .result
            .ok_or_else(|| ClientError::Protocol("ok response without a result".into()))
    }

    /// The `status.get` surface as the shell needs it: live data, or a reason — never a guess.
    pub fn status(&self) -> DaemonState {
        match self.request("status.get") {
            Ok(value) => match serde_json::from_value::<Status>(value) {
                Ok(status) => DaemonState::Live(status),
                Err(error) => DaemonState::Degraded {
                    reason: ClientError::Protocol(format!("status.get shape: {error}")).to_string(),
                },
            },
            Err(error) => DaemonState::Degraded {
                reason: error.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::thread;

    use agenthound_core::ipc::{IpcServer, Status as CoreStatus, handle_request, read_token};

    use super::*;

    /// A daemon that answers `requests` connections, then stops.
    fn serve(server: Arc<IpcServer>, requests: usize) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            for _ in 0..requests {
                let Ok(mut connection) = server.accept() else {
                    return;
                };
                let line = connection.read_line().expect("request line");
                let request: Request = serde_json::from_str(line.trim()).expect("request json");
                let response = handle_request(&server, &request);
                let body = serde_json::to_string(&response).expect("response json");
                connection.write_line(&body).expect("write response");
            }
        })
    }

    fn socket_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ah-ui-{}-{name}.sock", std::process::id()))
    }

    /// The live-daemon tests below change process-wide environment (socket, config home), so
    /// they run one at a time and restore what they found. The config home lock is shared with
    /// the bridge's autostart test, which changes the same variable.
    fn lock_env() -> std::sync::MutexGuard<'static, ()> {
        crate::bridge::CONFIG_ENV_LOCK
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The config sensor's baseline for the fake home's `~/.claude/settings.json`: no telemetry key.
    const BASELINE_SETTINGS: &str = "{\"model\":\"x\"}\n";
    /// The change AI-REL-001's telemetry branch matches (`DISABLE_TELEMETRY` truthy), written the
    /// way a user would write it.
    const TELEMETRY_CHANGE: &str = "{\"model\":\"x\",\"env\":{\"DISABLE_TELEMETRY\":\"1\"}}\n";

    /// Polls `timeline.query` until it lists an episode, or 5 s pass; returns the last answer.
    fn wait_for_episode(mut query: impl FnMut() -> Value) -> Value {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let rows = query();
            if rows.as_array().is_some_and(|rows| !rows.is_empty())
                || std::time::Instant::now() >= deadline
            {
                return rows;
            }
            thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn live_daemon(
        name: &str,
        status: CoreStatus,
    ) -> (PathBuf, Arc<IpcServer>, thread::JoinHandle<()>) {
        let path = socket_path(name);
        let server = Arc::new(IpcServer::bind(&path).expect("bind"));
        server.set_status(status);
        let handle = serve(server.clone(), 1);
        (path, server, handle)
    }

    #[test]
    fn ipc_status_reads_the_live_daemon() {
        let (path, _server, handle) = live_daemon(
            "live",
            CoreStatus {
                verdict: "hot".into(),
                posture: "at-risk".into(),
                sensors: vec!["net".into(), "file".into()],
                gaps: vec!["dns-name-visibility".into()],
                no_egress: false,
                first_seen_since: None,
                learn: Some("Learning (day 2 of 7)".into()),
                profile: "balanced".into(),
                sources: vec!["process: procfs poll".into()],
                rules_bundle: "shipped with this build (0.1.0)".into(),
                snoozes: vec![agenthound_core::ipc::Snooze {
                    scope: "rule".into(),
                    value: "AI-REL-001".into(),
                    reason: "the team gateway".into(),
                    until: 1_800_000_000,
                }],
            },
        );
        let state = DaemonClient::new(&path).status();
        handle.join().expect("server thread");
        let _ = std::fs::remove_file(&path);

        match state {
            DaemonState::Live(status) => {
                assert_eq!(status.verdict, "hot");
                assert_eq!(status.posture, "at-risk");
                assert_eq!(status.sensors, vec!["net".to_string(), "file".to_string()]);
                assert_eq!(status.gaps, vec!["dns-name-visibility".to_string()]);
            }
            DaemonState::Degraded { reason } => {
                panic!("expected live data, got degraded: {reason}")
            }
        }
    }

    #[test]
    fn ipc_missing_daemon_is_degraded_not_mock() {
        let path = socket_path("missing");
        let _ = std::fs::remove_file(&path);
        let state = DaemonClient::new(&path).status();
        match state {
            DaemonState::Degraded { reason } => {
                assert!(
                    reason.contains("unreachable"),
                    "the reason must name the missing daemon: {reason}"
                );
            }
            DaemonState::Live(status) => {
                panic!("no daemon, yet the client reported a verdict: {status:?}")
            }
        }
    }

    #[test]
    fn ipc_invalid_token_is_degraded() {
        let (path, server, handle) = live_daemon("token", CoreStatus::default());
        let state = DaemonClient::with_token(&path, "not-the-token").status();
        handle.join().expect("server thread");
        let _ = std::fs::remove_file(&path);

        match state {
            DaemonState::Degraded { reason } => {
                assert!(reason.contains("invalid token"), "got: {reason}")
            }
            DaemonState::Live(_) => panic!("a refused request must not look live"),
        }

        // The daemon publishes the real token next to the socket; the client picks it up.
        assert_eq!(read_token(&path).as_deref(), Some(server.token().as_str()));
    }

    /// T-146: every method `docs/desktop.md` §5 lists answers on a live daemon, and none of
    /// them is `unknown method`. The event seeded below fires AI-REL-001, so the incident methods
    /// have something real to triage instead of a stub answer.
    #[test]
    fn ipc_every_section_five_method_round_trips_on_a_live_daemon() {
        use std::time::{Duration, Instant};

        use daemon::{RunConfig, run};

        let dir = std::env::temp_dir().join(format!(
            "ah-ui-methods-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = dir.join("home");
        let data = dir.join("data");
        let config_dir = dir.join("config");
        std::fs::create_dir_all(data.join("agenthound")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config_dir).unwrap();

        // The config sensor's first read of this file is its baseline, so the file exists before
        // the daemon starts; the telemetry change is written once the daemon answers (below).
        let settings_file = home.join(".claude").join("settings.json");
        std::fs::create_dir_all(settings_file.parent().unwrap()).unwrap();
        std::fs::write(&settings_file, BASELINE_SETTINGS).unwrap();

        // `settings.set`/`settings.reset` write the config document: keep them off the real one.
        let _env = lock_env();
        let previous = std::env::var_os("XDG_CONFIG_HOME");
        // SAFETY: `lock_env` keeps the environment-changing tests apart, and the value is
        // restored before this one returns.
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &config_dir) };

        let socket = dir.join("daemon.sock");
        let settings = RunConfig {
            store_path: data.join("agenthound").join("events.db"),
            alert_path: data.join("agenthound").join("alerts.jsonl"),
            watch_dirs: Vec::new(),
            config_files: vec![settings_file.clone()],
            sinks: Vec::new(),
            no_egress: false,
            home: Some(home.clone()),
            socket_path: Some(socket.clone()),
            socket_required: true,
            run_for: Some(Duration::from_secs(8)),
        };
        let runner = thread::spawn(move || run(&settings));

        let deadline = Instant::now() + Duration::from_secs(5);
        while read_token(&socket).is_none() {
            assert!(
                Instant::now() < deadline,
                "the daemon never bound its socket"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let client = DaemonClient::new(&socket);

        let status = client.request("status.get").expect("status.get");
        assert!(status["verdict"].is_string());
        std::fs::write(&settings_file, TELEMETRY_CHANGE).unwrap();

        let agents = client.request("agents.list").expect("agents.list");
        assert!(agents.is_array(), "agents.list answers rows: {agents}");

        let timeline =
            wait_for_episode(|| client.request("timeline.query").expect("timeline.query"));
        let entries = timeline.as_array().expect("timeline rows");
        assert!(
            entries.iter().any(|entry| entry["episode"]["tier"] == "D2"),
            "the seeded finding is an episode: {timeline}"
        );

        let incident = client.request("incident.get").expect("incident.get");
        assert_eq!(incident["rule"].as_str(), Some("AI-REL-001"));
        let id = incident["id"].as_str().expect("incident id").to_string();

        let acked = client
            .request_with_args("incident.ack", serde_json::json!({ "id": id }))
            .expect("incident.ack");
        assert_eq!(acked["acknowledged"], true);

        let snoozed = client
            .request_with_args(
                "incident.snooze",
                serde_json::json!({ "id": id, "minutes": 30 }),
            )
            .expect("incident.snooze");
        assert!(snoozed["snoozed_until"].as_i64().unwrap_or(0) > 0);

        let snapshot = client.request("settings.get").expect("settings.get");
        assert!(snapshot["values"]["app.theme"].is_string());

        client
            .request_with_args(
                "settings.set",
                serde_json::json!({ "path": "app.theme", "value": "dark" }),
            )
            .expect("settings.set");
        let after = client.request("settings.get").expect("settings.get again");
        assert_eq!(after["values"]["app.theme"].as_str(), Some("dark"));
        assert_eq!(after["sources"]["app.theme"].as_str(), Some("file"));

        client.request("settings.reset").expect("settings.reset");
        assert!(
            !config_dir.join("agenthound").join("config.toml").exists(),
            "reset removes the document it was asked to reset"
        );

        let scan = client.request("scan.start").expect("scan.start");
        assert_eq!(scan["cancelled"], false);
        client.request("scan.cancel").expect("scan.cancel");

        let sink = client
            .request_with_args("sinks.test", serde_json::json!({ "index": 0 }))
            .expect("sinks.test");
        assert_eq!(
            sink["ok"], true,
            "the local file sink accepts the test: {sink}"
        );

        let doctor = client.request("doctor.report").expect("doctor.report");
        assert!(
            doctor["capabilities"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );

        let bundle = client
            .request_with_args(
                "export.bundle",
                serde_json::json!({ "id": id, "include_paths": false }),
            )
            .expect("export.bundle");
        assert!(
            std::path::Path::new(bundle["path"].as_str().unwrap_or_default()).is_file(),
            "the bundle is written: {bundle}"
        );

        runner
            .join()
            .expect("daemon thread")
            .expect("the daemon run");

        match previous {
            Some(value) => unsafe { std::env::set_var("XDG_CONFIG_HOME", value) },
            None => unsafe { std::env::remove_var("XDG_CONFIG_HOME") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// T-147: one write per screen goes through the exact function the Tauri command calls, and
    /// the daemon accepts it because the arguments reach it. A write without its arguments is
    /// still refused, which is what the window used to send.
    #[test]
    fn ipc_args_each_screen_writes_through_the_shell_command() {
        use std::time::{Duration, Instant};

        use daemon::{RunConfig, run};

        use crate::bridge;

        let _env = lock_env();
        let dir = std::env::temp_dir().join(format!(
            "ah-ui-args-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let home = dir.join("home");
        let data = dir.join("data");
        let config_dir = dir.join("config");
        std::fs::create_dir_all(data.join("agenthound")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&config_dir).unwrap();

        // The config sensor's baseline is the file as it is before the daemon starts.
        let settings_file = home.join(".claude").join("settings.json");
        std::fs::create_dir_all(settings_file.parent().unwrap()).unwrap();
        std::fs::write(&settings_file, BASELINE_SETTINGS).unwrap();

        let previous_socket = std::env::var_os("AGENTHOUNDD_SOCKET");
        let previous_config = std::env::var_os("XDG_CONFIG_HOME");
        let socket = dir.join("daemon.sock");
        // SAFETY: `lock_env` serialises this with the other environment-changing test, and both
        // values are restored before returning.
        unsafe {
            std::env::set_var("AGENTHOUNDD_SOCKET", &socket);
            std::env::set_var("XDG_CONFIG_HOME", &config_dir);
        }

        let settings = RunConfig {
            store_path: data.join("agenthound").join("events.db"),
            alert_path: data.join("agenthound").join("alerts.jsonl"),
            watch_dirs: Vec::new(),
            config_files: vec![settings_file.clone()],
            sinks: Vec::new(),
            no_egress: false,
            home: Some(home.clone()),
            socket_path: Some(socket.clone()),
            socket_required: true,
            run_for: Some(Duration::from_secs(8)),
        };
        let runner = thread::spawn(move || run(&settings));

        let deadline = Instant::now() + Duration::from_secs(5);
        while read_token(&socket).is_none() {
            assert!(
                Instant::now() < deadline,
                "the daemon never bound its socket"
            );
            thread::sleep(Duration::from_millis(20));
        }
        std::fs::write(&settings_file, TELEMETRY_CHANGE).unwrap();
        let _episodes =
            wait_for_episode(|| bridge::request("timeline.query").expect("timeline.query"));

        // Settings screen: *Save* is `settings.set` with the key and its value.
        bridge::request_with_args(
            "settings.set",
            serde_json::json!({ "path": "app.theme", "value": "dark" }),
        )
        .expect("settings.set with its arguments");
        let snapshot = bridge::request("settings.get").expect("settings.get");
        assert_eq!(snapshot["values"]["app.theme"].as_str(), Some("dark"));

        // Settings screen: *Send test* is `sinks.test` by index (the local log when none is set).
        let sink = bridge::request_with_args("sinks.test", serde_json::json!({ "index": 0 }))
            .expect("sinks.test with its index");
        assert_eq!(sink["ok"], true, "the file sink accepts the test: {sink}");

        // Incident screen: triage and export name the incident.
        let incident = bridge::request("incident.get").expect("incident.get");
        let id = incident["id"].as_str().expect("incident id").to_string();
        let acked = bridge::request_with_args("incident.ack", serde_json::json!({ "id": id }))
            .expect("incident.ack with its id");
        assert_eq!(acked["acknowledged"], true);
        bridge::request_with_args(
            "incident.snooze",
            serde_json::json!({ "id": id, "minutes": 30 }),
        )
        .expect("incident.snooze with its minutes");
        let bundle = bridge::request_with_args(
            "export.bundle",
            serde_json::json!({ "id": id, "include_paths": false }),
        )
        .expect("export.bundle with its options");
        assert!(std::path::Path::new(bundle["path"].as_str().unwrap_or_default()).is_file());

        // Wizard: choosing a channel writes `alerts.sinks` with the value the step collected,
        // then `sinks.test` names the index that write created.
        bridge::request_with_args(
            "settings.set",
            serde_json::json!({
                "path": "alerts.sinks",
                "value": [{ "type": "file", "path": data.join("alerts.jsonl").display().to_string() }],
            }),
        )
        .expect("the wizard's channel write");
        let wizard_sink =
            bridge::request_with_args("sinks.test", serde_json::json!({ "index": 0 }))
                .expect("sinks.test for the channel just written");
        assert_eq!(
            wizard_sink["ok"], true,
            "the written channel accepts a test: {wizard_sink}"
        );

        // T-149: Telegram is written with both values the schema needs. The empty chat id the
        // editors used to send is refused by the daemon, which is the bug this card fixes.
        let telegram = serde_json::json!([
            { "type": "file", "path": data.join("alerts.jsonl").display().to_string() },
            { "type": "telegram", "token": "123456:bot-token", "chat_id": "-100200" },
        ]);
        bridge::request_with_args(
            "settings.set",
            serde_json::json!({ "path": "alerts.sinks", "value": telegram }),
        )
        .expect("a Telegram channel with a token and a chat id");
        let stored = bridge::request("settings.get").expect("settings.get after the write");
        assert_eq!(
            stored["values"]["alerts.sinks"][1]["chat_id"].as_str(),
            Some("-100200"),
            "the daemon stored the chat id: {stored}"
        );
        match bridge::request_with_args(
            "settings.set",
            serde_json::json!({
                "path": "alerts.sinks",
                "value": [{ "type": "telegram", "token": "123456:bot-token", "chat_id": "" }],
            }),
        ) {
            Err(ClientError::Refused(reason)) => {
                assert!(
                    reason.contains("chat id"),
                    "the refusal names the gap: {reason}"
                )
            }
            other => panic!("an empty chat id must be refused: {other:?}"),
        }

        // The old shape — a method with no arguments — is still refused, so this test cannot
        // pass if the arguments are dropped on the way.
        match bridge::request("settings.set") {
            Err(ClientError::Refused(reason)) => {
                assert!(
                    reason.contains("path"),
                    "the refusal names what it needs: {reason}"
                )
            }
            other => panic!("a write with no arguments must be refused: {other:?}"),
        }

        runner
            .join()
            .expect("daemon thread")
            .expect("the daemon run");

        unsafe {
            match previous_socket {
                Some(value) => std::env::set_var("AGENTHOUNDD_SOCKET", value),
                None => std::env::remove_var("AGENTHOUNDD_SOCKET"),
            }
            match previous_config {
                Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ipc_token_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (path, _server, _handle) = live_daemon("perms", CoreStatus::default());
        let token_path = agenthound_core::ipc::token_path(&path);
        let mode = std::fs::metadata(&token_path)
            .expect("token file exists")
            .permissions()
            .mode()
            & 0o777;
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&token_path);
        assert_eq!(mode, 0o600, "the token is readable only by its owner");
    }
}
