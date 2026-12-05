//! What the Tauri commands do, kept free of Tauri so the tests can drive it.
//!
//! `main.rs` is only a thin `#[tauri::command]` wrapper around these functions.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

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

/// The daemon binary: `$AGENTHOUNDD_BIN`, else the copy next to this shell
/// (`target/debug/agenthoundd`), else nothing — `start_monitoring` then lets `PATH` decide.
pub fn daemon_binary() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("AGENTHOUNDD_BIN").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let exe = std::env::current_exe().ok()?;
    sibling_daemon(exe.parent()?)
}

/// The daemon shipped beside the shell. Split out so a test can point it at a fake directory.
pub fn sibling_daemon(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join("agenthoundd");
    candidate.is_file().then_some(candidate)
}

/// `docs/desktop.md` §8: *Start monitoring* runs the daemon and waits for its socket.
///
/// It waits for the socket rather than for the process, because the daemon binds before its
/// sensors start; if no socket appears the answer is still `degraded`, with the client's reason.
pub fn start_monitoring() -> DaemonState {
    if let live @ DaemonState::Live(_) = status() {
        return live;
    }
    let mut command = match daemon_binary() {
        Some(binary) => Command::new(binary),
        None => Command::new("agenthoundd"),
    };
    // Detached on purpose: quitting the window stops the app only, and the daemon keeps running.
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Err(error) = command.spawn() {
        return DaemonState::Degraded {
            reason: format!("could not start agenthoundd: {error}"),
        };
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let live @ DaemonState::Live(_) = status() {
            return live;
        }
        if Instant::now() >= deadline {
            return status();
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Any other method of `docs/desktop.md` §5, passed through unchanged.
pub fn request(method: &str) -> Result<Value, ClientError> {
    DaemonClient::new(socket_path()).request(method)
}

/// *Open in editor* (`docs/desktop.md` §3, `ARCHITECTURE.md` §11.4): the desktop opens the config
/// file the user already owns. There is no daemon method for it — the daemon has no window — so
/// the path `settings.get` reported for `app.config_path` goes to the shell's own opener.
pub fn open_config(path: &str) -> Result<(), String> {
    open_config_with(path, opener())
}

/// The desktop's opener: `xdg-open` where freedesktop applies, `open` on macOS, `explorer` on
/// Windows. Split out so a test can name a stub instead.
fn opener() -> &'static str {
    if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(target_os = "windows") {
        "explorer"
    } else {
        "xdg-open"
    }
}

/// The same, with the program named. A relative path is refused rather than resolved against the
/// app's working directory: the file the window shows is the daemon's absolute `app.config_path`.
pub fn open_config_with(path: &str, program: &str) -> Result<(), String> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return Err(format!("not an absolute path: {}", path.display()));
    }
    Command::new(program)
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_child| ())
        .map_err(|error| format!("cannot run {program}: {error}"))
}

/// The same round trip with the method's arguments (`settings.set`'s `path`/`value`,
/// `sinks.test`'s `index`, an incident `id`). `daemon_request` forwards what the window sent
/// instead of dropping it (T-147).
pub fn request_with_args(method: &str, args: Value) -> Result<Value, ClientError> {
    DaemonClient::new(socket_path()).request_with_args(method, args)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// §8's *Start monitoring* has to find the daemon without a PATH lookup when the app ships it
    /// beside the shell: that is the only location the bundle guarantees.
    #[test]
    fn ipc_start_monitoring_finds_the_daemon_next_to_the_shell() {
        let dir = std::env::temp_dir().join(format!("ah-ui-bin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        assert_eq!(sibling_daemon(&dir), None, "no binary, no path");

        let binary = dir.join("agenthoundd");
        std::fs::write(&binary, b"#!/bin/sh\n").expect("fake daemon");
        assert_eq!(sibling_daemon(&dir), Some(binary.clone()));
        let _ = std::fs::remove_file(&binary);
        let _ = std::fs::remove_dir(&dir);
    }

    /// ARCHITECTURE §11.4: *Open in editor* hands the absolute config path to the desktop's
    /// opener. The script stands in for `xdg-open` and records what it was given; a relative path
    /// never reaches it.
    #[test]
    fn ipc_open_config_hands_the_absolute_path_to_the_opener() {
        use std::os::unix::fs::PermissionsExt;
        use std::time::{Duration, Instant};

        let dir = std::env::temp_dir().join(format!("ah-ui-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let seen = dir.join("seen.txt");
        let opener = dir.join("opener.sh");
        std::fs::write(
            &opener,
            format!("#!/bin/sh\nprintf '%s' \"$1\" > '{}'\n", seen.display()),
        )
        .expect("stub opener");
        std::fs::set_permissions(&opener, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        let config = dir
            .join("home")
            .join(".config")
            .join("agenthound")
            .join("config.toml");
        std::fs::create_dir_all(config.parent().expect("parent")).expect("config dir");
        std::fs::write(&config, "[app]\n").expect("config file");

        open_config_with(&config.display().to_string(), &opener.display().to_string())
            .expect("the opener runs");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen.is_file() {
            assert!(
                Instant::now() < deadline,
                "the opener was never given the path"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(&seen).expect("what the opener saw"),
            config.display().to_string()
        );

        match open_config_with("config.toml", &opener.display().to_string()) {
            Err(reason) => assert!(reason.contains("absolute"), "got: {reason}"),
            Ok(()) => panic!("a relative path must not reach the opener"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
