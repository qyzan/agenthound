//! Which capabilities this process actually holds, and which source that selects (T-204).
//!
//! ADR-0010's Strict profile prefers the kernel's own sources when the process can use them:
//! `CAP_NET_ADMIN` lets the proc connector replace the 5 s procfs poll, and `CAP_SYS_ADMIN`
//! would let fanotify name the process behind a read of a secret. The daemon probes once at
//! start and says which source it is using, so a run never looks more capable than it is.

/// Capability numbers from `linux/capability.h`.
pub const CAP_NET_ADMIN: u32 = 12;
pub const CAP_SYS_ADMIN: u32 = 21;

/// The capabilities this process holds (only the two the sources are chosen by).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub net_admin: bool,
    pub sys_admin: bool,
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
        }
    }

    /// This process's effective capabilities, from `/proc/self/status`.
    ///
    /// A mask that cannot be read is no capabilities: a run that cannot prove it holds the
    /// privilege must not act as if it does.
    pub fn probe() -> Self {
        Self::from_mask(effective_mask().unwrap_or(0))
    }

    /// The sources these capabilities select.
    pub fn sources(&self) -> Sources {
        Sources {
            process: if self.net_admin {
                ProcessSource::Connector
            } else {
                ProcessSource::Poll
            },
        }
    }
}

/// `CapEff` from `/proc/self/status`, in hex.
fn effective_mask() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
}
