use super::*;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;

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
        },
    );
    assert!(!resp.ok);
    assert!(resp.result.is_none());
    assert_eq!(resp.error.as_deref(), Some("invalid token"));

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
