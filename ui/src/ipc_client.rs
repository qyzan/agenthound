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
        let mut stream = UnixStream::connect(&self.socket).map_err(|error| {
            ClientError::Unreachable(format!("{}: {error}", self.socket.display()))
        })?;
        let request = Request {
            method: method.to_string(),
            token: self.token(),
        };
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
