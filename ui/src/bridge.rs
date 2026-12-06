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
///
/// An installed package puts it in the same directory as the shell (`usr/bin` in a `.deb`, the
/// `.app`'s `Contents/MacOS`, or the install dir on Windows), which is why the suffix matters.
pub fn sibling_daemon(dir: &Path) -> Option<PathBuf> {
    let candidate = dir.join(format!("agenthoundd{}", std::env::consts::EXE_SUFFIX));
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
    let binary = daemon_binary();
    if let Err(error) = spawn_daemon(binary.as_deref()) {
        return DaemonState::Degraded {
            reason: format!("could not start agenthoundd: {error}"),
        };
    }
    // Generous: the first run can migrate a large store before the socket appears, and the notice
    // should not call a daemon that is still starting a failure.
    let deadline = Instant::now() + Duration::from_secs(10);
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

/// Runs `agenthoundd` so that quitting the window never stops it.
///
/// A desktop launcher (KDE, GNOME) starts the shell inside a transient systemd unit, and systemd
/// kills every process left in the unit's cgroup when the unit stops — a plain `spawn` would
/// therefore take the daemon down with the window (the opposite of `docs/desktop.md` §4). When the
/// shell itself is under systemd, the daemon gets its own transient unit; anywhere else (terminal,
/// macOS, Windows) the detached child already outlives the window.
fn spawn_daemon(binary: Option<&Path>) -> std::io::Result<()> {
    let program = binary
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from(format!("agenthoundd{}", std::env::consts::EXE_SUFFIX)));
    if cfg!(target_os = "linux") && std::env::var_os("INVOCATION_ID").is_some() {
        let mut run = Command::new("systemd-run");
        run.args([
            "--user",
            "--quiet",
            "--collect",
            "--unit=agenthoundd",
            "--service-type=exec",
        ]);
        // The unit starts from the user manager's environment; pass the socket choice through so
        // the daemon binds where this shell is looking.
        for name in ["AGENTHOUNDD_SOCKET", "AGENTHOUNDD_RUN_MS"] {
            if let Some(value) = std::env::var_os(name) {
                run.arg(format!("--setenv={name}={}", value.to_string_lossy()));
            }
        }
        run.arg(&program)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(started) = run.status()
            && started.success()
        {
            return Ok(());
        }
        // No user manager (or it refused): the detached child is still better than nothing.
    }
    Command::new(&program)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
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

/// `$XDG_CONFIG_HOME/autostart` — where a freedesktop session looks for login entries — with
/// `~/.config/autostart` when the variable is unset (T-235).
pub fn autostart_dir() -> PathBuf {
    match std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        Some(config) => PathBuf::from(config),
        None => std::env::var_os("HOME")
            .filter(|value| !value.is_empty())
            .map(|home| PathBuf::from(home).join(".config"))
            .unwrap_or_else(std::env::temp_dir),
    }
    .join("autostart")
}

/// The entry `app.autostart` installs.
pub fn autostart_entry() -> PathBuf {
    autostart_dir().join("agenthound.desktop")
}

/// What the session runs: this shell. The entry is the app's own, so it names the binary that
/// wrote it rather than whatever `PATH` finds later.
pub fn autostart_exec() -> String {
    std::env::current_exe()
        .map(|exe| exe.display().to_string())
        .unwrap_or_else(|_| "agenthound".to_string())
}

/// The `.desktop` body (freedesktop *Desktop Entry*): the session's login list needs the type,
/// the name and the command; the last line tells GNOME-family sessions it is wanted.
fn desktop_entry(exec: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName=AgentHound\n\
         Comment=AI agent monitor\nExec={exec}\nTerminal=false\n\
         X-GNOME-Autostart-enabled=true\n"
    )
}

/// `app.autostart` (T-235): write the login entry, or remove it. `enabled = false` on a machine
/// that never had one is not an error — the entry is absent either way, which is what was asked.
pub fn apply_autostart(enabled: bool, exec: &str) -> Result<PathBuf, String> {
    let path = autostart_entry();
    if !enabled {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(path),
            Err(error) => Err(format!("{}: {error}", path.display())),
        };
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }
    std::fs::write(&path, desktop_entry(exec))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

/// The same round trip with the method's arguments (`settings.set`'s `path`/`value`,
/// `sinks.test`'s `index`, an incident `id`). `daemon_request` forwards what the window sent
/// instead of dropping it (T-147).
pub fn request_with_args(method: &str, args: Value) -> Result<Value, ClientError> {
    DaemonClient::new(socket_path()).request_with_args(method, args)
}

/// Every test that points `$XDG_CONFIG_HOME` at a fake home holds this, across modules: the
/// autostart test here and the live-daemon tests in `ipc_client` change the same variable, so one
/// lock per module let them race (T-267).
#[cfg(test)]
pub(crate) static CONFIG_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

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

    /// T-235: `app.autostart` is a file in the session's login list, and turning it off takes the
    /// entry away again — read from the fake `$XDG_CONFIG_HOME` the test points the shell at.
    #[test]
    fn autostart_on_writes_the_entry_and_off_removes_it() {
        let _guard = CONFIG_ENV_LOCK
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let home = std::env::temp_dir().join(format!(
            "ah-ui-autostart-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|ago| ago.subsec_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&home).expect("fake home");
        // SAFETY: `CONFIG_ENV_LOCK` keeps the environment-changing tests apart, and both save
        // the previous value and put it back before they let go of the lock.
        let saved = std::env::var_os("XDG_CONFIG_HOME");
        unsafe { std::env::set_var("XDG_CONFIG_HOME", &home) };
        let entry = home.join("autostart").join("agenthound.desktop");
        assert_eq!(
            autostart_entry(),
            entry,
            "the entry sits in the fake config home"
        );
        assert!(
            !entry.exists(),
            "nothing is installed until the key says so"
        );

        apply_autostart(true, "/opt/agenthound/bin/agenthound").expect("the entry is written");
        let body = std::fs::read_to_string(&entry).expect("the entry is a file");
        assert!(body.starts_with("[Desktop Entry]\n"), "{body:?}");
        assert!(
            body.contains("Exec=/opt/agenthound/bin/agenthound\n"),
            "{body:?}"
        );
        assert!(
            body.contains("Type=Application"),
            "a session needs the type: {body:?}"
        );
        assert!(
            autostart_dir().starts_with(&home),
            "the directory is the fake one"
        );

        apply_autostart(false, "/opt/agenthound/bin/agenthound").expect("the entry is removed");
        assert!(!entry.exists(), "off takes the entry away");
        apply_autostart(false, "/opt/agenthound/bin/agenthound")
            .expect("removing an absent entry is not an error");

        unsafe {
            match saved {
                Some(value) => std::env::set_var("XDG_CONFIG_HOME", value),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
        }
        let _ = std::fs::remove_dir_all(&home);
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
