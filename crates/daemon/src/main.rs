//! `agenthoundd` — the background monitor.
//!
//! The run loop lives in this crate's library (`daemon::run`) so `agenthound up` can share it
//! (T-131); the binary only maps its result to an exit code.

use std::process::ExitCode;

fn main() -> ExitCode {
    match daemon::run(&daemon::RunConfig::from_env()) {
        Ok(_report) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("agenthoundd: {error}");
            ExitCode::FAILURE
        }
    }
}
