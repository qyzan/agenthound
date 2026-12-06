//! Tauri shell for agenthound: the socket client, the ts-rs types and the single-instance guard.
//!
//! The window itself (`src/main.rs`) is behind the `desktop` feature because it needs the
//! GTK/WebKit development packages; everything it does is testable here without them.

pub mod bridge;
pub mod ipc_client;
pub mod single_instance;
pub mod types;
pub mod window_close;

#[cfg(test)]
mod tests {
    use super::types::*;

    /// Instantiating the types makes ts-rs write `src/types.generated.ts`, the contract the
    /// UI imports; a type that stops exporting shows up as a diff in that file.
    #[test]
    fn ts_types_exist() {
        let _ = IpcError::Io(String::new());
        let _ = Status {
            verdict: String::new(),
            posture: String::new(),
            sensors: vec![],
            gaps: vec![],
            rules_bundle: String::new(),
        };
        let _ = SessionToken(String::new());
        let _ = Request {
            method: String::new(),
            token: None,
            args: None,
        };
        let _ = Response {
            ok: true,
            result: None,
            error: None,
        };
        let _ = FiveLineContract {
            what_happened: String::new(),
            who: String::new(),
            r#where: String::new(),
            why: String::new(),
            do_next: String::new(),
        };
        let _ = DaemonState::Degraded {
            reason: String::new(),
        };
    }
}
