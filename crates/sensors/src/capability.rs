//! Which capabilities this process actually holds, and which source that selects (T-204).
//!
//! ADR-0010's Strict profile prefers the kernel's own sources when the process can use them:
//! `CAP_NET_ADMIN` lets the proc connector replace the 5 s procfs poll, and `CAP_SYS_ADMIN`
//! would let fanotify name the process behind a read of a secret. The daemon probes once at
//! start and says which source it is using, so a run never looks more capable than it is.
//!
//! T-268: the bit alone is not enough. Inside a user namespace (`unshare -r`) `CAP_NET_ADMIN`
//! is present, the connector binds, and it then delivers nothing. So the probe proves the
//! connector with a `/bin/true` of its own, and a run that cannot prove it says why it polls.

use std::time::{Duration, Instant};

use crate::proc_connector::{ProcConnector, ProcEventKind};

/// Capability numbers from `linux/capability.h`.
pub const CAP_NET_ADMIN: u32 = 12;
pub const CAP_SYS_ADMIN: u32 = 21;

/// How long the self-test waits for the exec of its own `/bin/true` (T-268).
const SELF_TEST_WINDOW: Duration = Duration::from_millis(500);

/// Why the connector is not the source, in the words Doctor shows.
const REASON_NO_NET_ADMIN: &str = "CAP_NET_ADMIN absent";
const REASON_NOT_OPENED: &str = "the proc connector could not be opened";
const REASON_SILENT: &str =
    "the proc connector bound but delivered no exec within 500 ms (user namespace?)";

/// The capabilities this process holds (only the two the sources are chosen by), and the
/// reason the connector was not used when the probe fell back to the poll (T-268).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub net_admin: bool,
    pub sys_admin: bool,
    /// `Some` when the process event source is the poll although the run could have asked for
    /// the connector. Set only by [`Capabilities::probe`].
    pub fallback_reason: Option<&'static str>,
}

/// Which process-event source the run uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessSource {
    /// The proc connector: exec/exit as the kernel reports them, with no `/proc` walk.
    Connector,
    /// The unprivileged fallback: a `/proc` walk, 5 s at IDLE and 1 s in a session.
    Poll,
}

impl ProcessSource {
    /// What `doctor.report` says this source can see.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Connector => "exec and exit events from the proc connector (CAP_NET_ADMIN)",
            Self::Poll => "a procfs poll, 5 s at IDLE and 1 s inside a session",
        }
    }
}

/// The sources a run with these capabilities uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sources {
    pub process: ProcessSource,
}

impl Capabilities {
    /// Decode an effective mask, as `CapEff` prints it.
    pub fn from_mask(mask: u64) -> Self {
        Self {
            net_admin: mask & (1 << CAP_NET_ADMIN) != 0,
            sys_admin: mask & (1 << CAP_SYS_ADMIN) != 0,
            fallback_reason: None,
        }
    }

    /// This process's effective capabilities, from `/proc/self/status`, with the connector
    /// proven by a self-test when `CAP_NET_ADMIN` is held (T-268).
    ///
    /// A mask that cannot be read is no capabilities: a run that cannot prove it holds the
    /// privilege must not act as if it does.
    pub fn probe() -> Self {
        let mut capabilities = Self::from_mask(effective_mask().unwrap_or(0));
        let (opened, exec_seen) = if capabilities.net_admin {
            connector_self_test()
        } else {
            (false, false)
        };
        let (_, reason) = judge_process_source(capabilities.net_admin, opened, exec_seen);
        capabilities.fallback_reason = reason;
        capabilities
    }

    /// The sources these capabilities select.
    pub fn sources(&self) -> Sources {
        Sources {
            process: if self.net_admin && self.fallback_reason.is_none() {
                ProcessSource::Connector
            } else {
                ProcessSource::Poll
            },
        }
    }
}

/// The source the proof selects, and the reason when it is not the connector (T-268).
///
/// Pure, so the proof is testable without the privilege: `opened` is whether the connector
/// bound, `exec_seen` whether the self-test's own exec came back on it.
pub fn judge_process_source(
    net_admin: bool,
    opened: bool,
    exec_seen: bool,
) -> (ProcessSource, Option<&'static str>) {
    if !net_admin {
        (ProcessSource::Poll, Some(REASON_NO_NET_ADMIN))
    } else if !opened {
        (ProcessSource::Poll, Some(REASON_NOT_OPENED))
    } else if !exec_seen {
        (ProcessSource::Poll, Some(REASON_SILENT))
    } else {
        (ProcessSource::Connector, None)
    }
}

/// Open the connector, run `/bin/true` under it and wait up to 500 ms for that pid's exec.
/// Returns `(opened, exec_seen)`. The connector is opened before the child starts so its exec
/// cannot be missed.
fn connector_self_test() -> (bool, bool) {
    let Ok(mut connector) = ProcConnector::open() else {
        return (false, false);
    };
    let Ok(mut child) = std::process::Command::new("/bin/true").spawn() else {
        return (true, false);
    };
    let pid = child.id();
    let deadline = Instant::now() + SELF_TEST_WINDOW;
    let exec_seen = loop {
        let seen = connector
            .drain()
            .iter()
            .any(|event| event.kind == ProcEventKind::Exec && event.pid == pid);
        if seen || Instant::now() >= deadline {
            break seen;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    drop(connector);
    let _ = child.wait();
    (true, exec_seen)
}

/// `CapEff` from `/proc/self/status`, in hex.
fn effective_mask() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_proof_connector_with_exec_is_the_source() {
        let (source, reason) = judge_process_source(true, true, true);
        assert_eq!(source, ProcessSource::Connector);
        assert_eq!(reason, None);
    }

    #[test]
    fn capability_proof_opened_without_exec_falls_back_with_reason() {
        let (source, reason) = judge_process_source(true, true, false);
        assert_eq!(source, ProcessSource::Poll);
        assert!(reason.is_some_and(|reason| reason.contains("no exec within 500 ms")));
    }

    #[test]
    fn capability_proof_not_opened_falls_back_with_reason() {
        let (source, reason) = judge_process_source(true, false, false);
        assert_eq!(source, ProcessSource::Poll);
        assert_eq!(reason, Some(REASON_NOT_OPENED));
    }

    #[test]
    fn capability_proof_without_net_admin_falls_back_with_reason() {
        let (source, reason) = judge_process_source(false, false, false);
        assert_eq!(source, ProcessSource::Poll);
        assert_eq!(reason, Some(REASON_NO_NET_ADMIN));
    }

    #[test]
    fn capability_fallback_reason_overrides_the_bit() {
        let proven = Capabilities {
            net_admin: true,
            sys_admin: false,
            fallback_reason: None,
        };
        assert_eq!(proven.sources().process, ProcessSource::Connector);
        let fallen = Capabilities {
            fallback_reason: Some(REASON_SILENT),
            ..proven
        };
        assert_eq!(fallen.sources().process, ProcessSource::Poll);
    }
}
