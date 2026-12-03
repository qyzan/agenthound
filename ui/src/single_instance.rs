//! One shell per user session.
//!
//! A second launch must hand its arguments to the running window instead of opening a second
//! tray icon and a second event subscription (`docs/desktop.md` §5: one subscription per window).
//! The Tauri plugin only covers launches that got as far as a webview; this guard is taken before
//! that, so a duplicate exits even when the display or the socket is not ready yet.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};

/// An exclusive `flock` on a lock file. The lock dies with the process, so a crash never leaves a
/// stale lock that would lock the user out of their own app.
pub struct SingleInstance {
    _lock: File,
    path: PathBuf,
}

impl SingleInstance {
    /// Take the lock, or report that another shell already holds it.
    pub fn acquire(path: impl AsRef<Path>) -> std::io::Result<Option<Self>> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&path)?;
        // SAFETY: `as_raw_fd` is a valid descriptor for as long as `lock` lives, and `flock`
        // only touches that descriptor.
        let rc = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Ok(None);
        }
        Ok(Some(Self { _lock: lock, path }))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("ah-ui-{}-{name}.lock", std::process::id()))
    }

    #[test]
    fn ipc_single_instance_refuses_a_second_shell() {
        let path = lock_path("one");
        let first = SingleInstance::acquire(&path)
            .expect("first acquire")
            .expect("first launch takes the lock");
        assert_eq!(first.path(), path.as_path());
        let second = SingleInstance::acquire(&path).expect("second acquire");
        assert!(
            second.is_none(),
            "a second launch must not get its own window"
        );
        drop(first);
        let third = SingleInstance::acquire(&path)
            .expect("third acquire")
            .expect("the lock is released with the first shell");
        drop(third);
        let _ = std::fs::remove_file(&path);
    }
}
