//! Tauri shell for agenthound.
//!
//! Socket client, ts-rs generated types, single-instance handling.

pub mod ipc_client;
pub mod types;

#[cfg(test)]
mod tests {
    use super::types::*;

    #[test]
    fn ipc_placeholder() {
        // smoke test
    }

    #[test]
    fn ts_types_exist() {
        // Instantiate types to trigger ts-rs export
        let _ = IpcError::Io(String::new());
        let _ = Status {
            verdict: String::new(),
            posture: String::new(),
            sensors: vec![],
            gaps: vec![],
        };
        let _ = SessionToken(String::new());
        let _ = Request {
            method: String::new(),
            token: None,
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
    }
}
