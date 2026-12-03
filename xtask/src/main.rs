//! Repository tasks: `cargo run -p xtask -- <task>`.
//!
//! Tasks are one line each on purpose. Spikes add their subcommand when their card runs
//! (`spike egress`, `spike hooks`, `spike inotify`); nothing is stubbed before then.

use std::env;
use std::ffi::OsString;
use std::process::{Command, ExitCode};

/// The gates CI runs, in the order a failure is cheapest to fix.
const GATES: &[(&str, &[&str])] = &[
    ("fmt", &["fmt", "--all", "--check"]),
    (
        "clippy",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    ),
    ("test", &["test", "--workspace"]),
];

fn main() -> ExitCode {
    match env::args().nth(1).as_deref() {
        Some("check") => check(),
        Some(other) => {
            eprintln!("xtask: unknown task `{other}`");
            usage();
            ExitCode::FAILURE
        }
        None => {
            usage();
            ExitCode::SUCCESS
        }
    }
}

fn usage() {
    println!("usage: cargo run -p xtask -- <task>");
    println!("  check   fmt --check, clippy --all-targets -D warnings, test (same gates as CI)");
}

/// Run every gate in order and stop at the first failure.
fn check() -> ExitCode {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));

    for (name, args) in GATES {
        println!("==> {name}: cargo {}", args.join(" "));
        match Command::new(&cargo).args(*args).status() {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!("xtask: `{name}` gate failed ({status})");
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!(
                    "xtask: could not run `{}`: {error}",
                    cargo.to_string_lossy()
                );
                return ExitCode::FAILURE;
            }
        }
    }

    println!("==> all gates passed");
    ExitCode::SUCCESS
}
