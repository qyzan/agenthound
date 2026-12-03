//! What the Tauri commands do, kept free of Tauri so the tests can drive it.
//!
//! `main.rs` is only a thin `#[tauri::command]` wrapper around these functions.

use std::path::PathBuf;

use serde_json::Value;

use crate::ipc_client::{ClientError, DaemonClient};
use crate::types::DaemonState;

/// The daemon's socket: `AGENTHOUNDD_SOCKET` wins (that is what the daemon reads), else
/// `$XDG_RUNTIME_DIR/agenthound/daemon.sock` (`crates/daemon/src/main.rs`).
pub fn socket_path() -> PathBuf {
    std::env::var_os("AGENTHOUNDD_SOCKET")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_socket_path)
}

pub fn default_socket_path() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("agenthound")
        .join("daemon.sock")
}

/// The single-instance lock next to the socket — per user session, like the socket.
pub fn instance_lock_path() -> PathBuf {
    let socket = socket_path();
    let dir = socket
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("agenthound"));
    dir.join("ui.lock")
}

/// `status.get`, as the shell renders it.
pub fn status() -> DaemonState {
    DaemonClient::new(socket_path()).status()
}

/// Any other method of `docs/desktop.md` §5, passed through unchanged.
pub fn request(method: &str) -> Result<Value, ClientError> {
    DaemonClient::new(socket_path()).request(method)
}
