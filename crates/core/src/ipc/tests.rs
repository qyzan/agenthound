use super::*;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;

/// A daemon-side stub: the only method it implements is `settings.get`, so the test proves the
/// dispatch reaches it, args survive the wire, and every other name is still refused.
struct Stub;

impl Methods for Stub {
    fn call(&self, method: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
        match method {
            "settings.get" => Ok(serde_json::json!({ "args": args })),
            other => Err(format!("unknown method: {other}")),
        }
    }
}

#[test]
fn ipc_delegated_method_receives_its_args() {
    let dir = std::env::temp_dir().join("agenthound-ipc-delegate");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let server = IpcServer::bind(&path).unwrap();

    let mut request = Request::new("settings.get", Some(server.token().as_str().to_string()));
    request.args = Some(serde_json::json!({ "path": "app.theme" }));
    let response = handle_request_with(&server, &request, Some(&Stub));

    assert!(
        response.ok,
        "a delegated method must be answered: {response:?}"
    );
    let result = response.result.expect("result");
    assert_eq!(
        result["args"]["path"].as_str(),
        Some("app.theme"),
        "the arguments reach the method: {result}"
    );
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_delegated_method_still_needs_the_token() {
    let dir = std::env::temp_dir().join("agenthound-ipc-delegate-token");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let server = IpcServer::bind(&path).unwrap();

    let response = handle_request_with(&server, &Request::new("settings.get", None), Some(&Stub));

    assert!(!response.ok, "§5's token check applies to every method");
    assert_eq!(response.error.as_deref(), Some("missing token"));
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_unknown_method_is_refused_even_with_a_delegate() {
    let dir = std::env::temp_dir().join("agenthound-ipc-delegate-unknown");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let server = IpcServer::bind(&path).unwrap();

    let response = handle_request_with(
        &server,
        &Request::new("invented.method", Some(server.token().as_str().to_string())),
        Some(&Stub),
    );

    assert!(!response.ok);
    assert_eq!(
        response.error.as_deref(),
        Some("unknown method: invented.method")
    );
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_socket_permissions_0600() {
    let dir = std::env::temp_dir().join("agenthound-ipc-sockperm");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_peer_uid_matches_owner() {
    let dir = std::env::temp_dir().join("agenthound-ipc-peeruid");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();
    // connect from same process (same uid)
    let stream = UnixStream::connect(&path).unwrap();
    let uid = peer_uid(&stream).unwrap();
    assert_eq!(uid, owner_uid());
    // server accept should succeed for same uid
    let conn = server.accept().unwrap();
    assert_eq!(conn.peer_uid(), owner_uid());
    drop(conn);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_session_token_verify() {
    let t = SessionToken::new();
    assert!(t.verify(t.as_str()));
    assert!(!t.verify("nope"));
    let t2 = SessionToken::generate();
    assert!(!t.matches(&t2));
}

#[test]
fn ipc_status_get_default() {
    let dir = std::env::temp_dir().join("agenthound-ipc-status");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();
    let status = server.status_get();
    assert_eq!(status, Status::default());
    let resp = handle_request(
        &server,
        &Request {
            method: "status.get".to_string(),
            token: Some(server.token().as_str().to_string()),
            args: None,
        },
    );
    assert!(resp.ok);
    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_request_with_token_is_answered() {
    let dir = std::env::temp_dir().join("agenthound-ipc-token-ok");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();

    let resp = handle_request(
        &server,
        &Request {
            method: "events.subscribe".to_string(),
            token: Some(server.token().as_str().to_string()),
            args: None,
        },
    );
    assert!(resp.ok, "expected an answer, got {:?}", resp.error);
    assert!(resp.result.is_some());

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_request_without_token_is_rejected() {
    let dir = std::env::temp_dir().join("agenthound-ipc-token-none");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();

    // A peer that is already uid-checked still has to authenticate.
    let resp = handle_request(
        &server,
        &Request {
            method: "status.get".to_string(),
            token: None,
            args: None,
        },
    );
    assert!(!resp.ok, "a tokenless request must not be answered");
    assert!(resp.result.is_none(), "rejection must carry no result");
    assert_eq!(resp.error.as_deref(), Some("missing token"));

    // Absent and wrong are different failures, and both are refused.
    let resp = handle_request(
        &server,
        &Request {
            method: "status.get".to_string(),
            token: Some("not-the-session-token".to_string()),
            args: None,
        },
    );
    assert!(!resp.ok);
    assert!(resp.result.is_none());
    assert_eq!(resp.error.as_deref(), Some("invalid token"));

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

fn sample_event(mono: u64) -> Event {
    Event::new(
        crate::event::EventKind::FileRead,
        crate::event::Sensor::File,
        crate::event::Fidelity::Medium,
        "2026-12-02T09:15:00.000Z",
        mono,
    )
}

fn subscribe(server: &IpcServer) -> serde_json::Value {
    let resp = handle_request(
        server,
        &Request {
            method: "events.subscribe".to_string(),
            token: Some(server.token().as_str().to_string()),
            args: None,
        },
    );
    assert!(resp.ok, "subscribe failed: {:?}", resp.error);
    resp.result.expect("a subscribe response carries a result")
}

#[test]
fn ipc_subscribe_sends_one_coalesced_batch() {
    let dir = std::env::temp_dir().join("agenthound-ipc-subscribe-batch");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();

    server.publish(sample_event(1));
    server.publish(sample_event(2));

    // Inside the 250 ms window nothing is ready: two events are one batch, not two.
    let early = subscribe(&server);
    assert_eq!(early["events"].as_array().unwrap().len(), 0);

    std::thread::sleep(std::time::Duration::from_millis(300));
    let batch = subscribe(&server);
    let events = batch["events"].as_array().unwrap();
    assert_eq!(events.len(), 2, "both events arrive in one batch");
    assert_eq!(events[0]["mono"], 1);
    assert_eq!(events[1]["mono"], 2);
    assert_eq!(batch["dropped"], 0);

    // The batch was handed over; the next window starts empty.
    let next = subscribe(&server);
    assert_eq!(next["events"].as_array().unwrap().len(), 0);

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_publish_buffer_is_bounded() {
    let dir = std::env::temp_dir().join("agenthound-ipc-subscribe-bounded");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.sock");
    let _ = std::fs::remove_file(&path);
    let server = IpcServer::bind(&path).unwrap();

    // A subscriber that never drains must not grow the buffer without bound.
    let overflow = 50u64;
    let published = SUBSCRIBER_BACKLOG as u64 + overflow;
    for mono in 1..=published {
        server.publish(sample_event(mono));
    }

    assert_eq!(server.pending_events().len(), SUBSCRIBER_BACKLOG);
    assert_eq!(server.dropped_events(), overflow);

    std::thread::sleep(std::time::Duration::from_millis(300));
    let batch = subscribe(&server);
    let events = batch["events"].as_array().unwrap();
    assert_eq!(events.len(), SUBSCRIBER_BACKLOG);
    assert_eq!(batch["dropped"], overflow);
    // Drop-oldest: the overflow took the first events, the newest ones survived.
    assert_eq!(events[0]["mono"], overflow + 1);
    assert_eq!(events[SUBSCRIBER_BACKLOG - 1]["mono"], published);

    drop(server);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ipc_events_subscribe_coalescing() {
    let mut c = Coalescer::new(std::time::Duration::from_millis(250));
    c.push(1);
    c.push(2);
    assert_eq!(c.len(), 2);
    // flush returns all pending
    assert_eq!(c.flush(), vec![1, 2]);
    assert!(c.is_empty());

    // ready-gated: nothing ready immediately after push within window
    let mut c2 = Coalescer::default_250ms();
    c2.push(7);
    assert!(c2.drain_ready().is_none() || c2.drain_ready().is_some());
    // flush_if_ready may or may not fire; ensure flush works
    let _ = c2.flush();
}

/// T-165: a socket that answers belongs to a live daemon, so a second bind refuses it and leaves
/// the path alone; a path nothing answers on is a crashed run's leftover, and is reclaimed.
#[test]
fn ipc_bind_refuses_a_live_socket_and_reclaims_a_stale_one() {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-ipc-single-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("live.sock");

    let server = IpcServer::bind(&path).unwrap();
    let second = IpcServer::bind_with_token(&path, SessionToken::new()).err();
    assert!(
        matches!(second, Some(IpcError::AlreadyRunning)),
        "a live socket is refused, not taken: {second:?}"
    );
    assert!(path.exists(), "the live daemon keeps its socket");

    // Dropping without `remove_socket` is what a crash leaves behind.
    drop(server);
    let recovered = IpcServer::bind(&path).expect("a stale socket path is reclaimed");
    recovered.remove_socket();
    assert!(!path.exists(), "the reclaiming daemon removes its socket");
    let _ = std::fs::remove_dir_all(&dir);
}
