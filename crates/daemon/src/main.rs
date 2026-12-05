//! `agenthoundd` — the background monitor.
//!
//! The run loop lives in this crate's library (`daemon::run`) so `agenthound up` can share it
//! (T-131); the binary maps its result to an exit code and answers `--help`/`--version` (T-160).
//!
//! The daemon takes no options: `$AGENTHOUNDD_SOCKET`, `$AGENTHOUNDD_RUN_MS`, `$HOME` and the
//! XDG directories configure it, and those keep working exactly as before.

use std::process::ExitCode;

use clap::Parser;

/// No arguments start the monitor; anything else is a flag this binary does not have.
#[derive(Parser)]
#[command(
    name = "agenthoundd",
    version,
    about = "agenthound's background monitor: sensors, detector, spool and the IPC socket"
)]
struct Cli {}

fn main() -> ExitCode {
    // Parsed before the store, the socket or any sensor exists: `--help`, `--version` and an
    // unknown flag must never start a monitor on the real home (T-160).
    let _cli = Cli::parse();

    match daemon::run(&daemon::RunConfig::from_env()) {
        Ok(_report) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("agenthoundd: {error}");
            ExitCode::FAILURE
        }
    }
}
