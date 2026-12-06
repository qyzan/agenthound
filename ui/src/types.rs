//! Type definitions for IPC and UI, exported to TypeScript by ts-rs.
//!
//! Regenerate with `cargo test -p ui ts_types_exist` (the `#[ts(export)]` derive writes
//! `ui/src/types.generated.ts`); that file is checked in so the UI builds without a Rust step.

use ts_rs::TS;

/// IPC error types, matching `crates/core/src/ipc/mod.rs`.
#[derive(TS, Debug, Clone, PartialEq, Eq)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub enum IpcError {
    Io(String),
    PeerUid,
    Token,
    Protocol,
    NotOwner,
}

/// Status from the daemon, matching `crates/core/src/ipc/mod.rs`.
#[derive(TS, Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub struct Status {
    pub verdict: String,
    pub posture: String,
    pub sensors: Vec<String>,
    pub gaps: Vec<String>,
    /// T-232: which rule bundle this run uses (`shipped …`, `stable <version> (<date>)`, or the
    /// refusal that kept the last good one) — Settings shows it next to `rules.channel`.
    pub rules_bundle: String,
}

impl From<agenthound_core::ipc::Status> for Status {
    fn from(status: agenthound_core::ipc::Status) -> Self {
        Self {
            verdict: status.verdict,
            posture: status.posture,
            sensors: status.sensors,
            gaps: status.gaps,
            rules_bundle: status.rules_bundle,
        }
    }
}

/// Session token, matching `crates/core/src/ipc/mod.rs`.
#[derive(TS, Debug, Clone, PartialEq, Eq)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub struct SessionToken(pub String);

/// IPC request, matching `crates/core/src/ipc/mod.rs`.
#[derive(TS, Debug, Clone, PartialEq, Eq)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub struct Request {
    pub method: String,
    #[ts(optional)]
    pub token: Option<String>,
    /// §5's method arguments; absent when the method needs none.
    #[ts(optional, type = "unknown")]
    pub args: Option<serde_json::Value>,
}

/// IPC response, matching `crates/core/src/ipc/mod.rs`.
#[derive(TS, Debug, Clone, PartialEq, Eq)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub struct Response {
    pub ok: bool,
    #[ts(optional)]
    pub result: Option<String>,
    #[ts(optional)]
    pub error: Option<String>,
}

/// Five-line contract for alert rendering.
#[derive(TS, Debug, Clone, PartialEq, Eq)]
#[ts(export, export_to = "../src/types.generated.ts")]
pub struct FiveLineContract {
    pub what_happened: String,
    pub who: String,
    pub r#where: String,
    pub why: String,
    pub do_next: String,
}

/// What the shell shows: either the daemon answered, or it is not there.
///
/// There is deliberately no third variant for "pretend": the previous client returned a
/// hard-coded clean verdict when it could not reach a socket, which is the one thing a security
/// UI must never do (`docs/desktop.md` §8, degraded states).
#[derive(TS, Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[ts(export, export_to = "../src/types.generated.ts")]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum DaemonState {
    Live(Status),
    Degraded { reason: String },
}
