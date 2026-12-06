//! Repository tasks: `cargo run -p xtask -- <task>`.
//!
//! Tasks are one line each on purpose. Spikes add their subcommand when their card runs
//! (`spike egress`, `spike hooks`, `spike inotify`); nothing is stubbed before then.

mod spike_egress;
mod spike_hooks;
mod spike_inotify;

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

/// Gates that only mean something where no agent is visible (T-246): this host runs one, so §6.4
/// keeps a session warm and these read a WARM loop instead of an IDLE one. `scripts/no-agent.sh`
/// runs them in a fresh user + PID namespace with the capability sources an ordinary user gets.
const NO_AGENT_GATES: &[(&str, &[&str])] = &[
    (
        "test-no-agent",
        &["test", "-p", "daemon", "--test", "runtime", "runtime_wake_"],
    ),
    (
        "idle-no-agent",
        &["test", "-p", "daemon", "--release", "--test", "idle_budget"],
    ),
];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("spike") => match args.get(1).map(String::as_str) {
            Some("egress") => {
                let mut requests = 50usize;
                let mut index = 2;
                while index < args.len() {
                    match args[index].as_str() {
                        "--requests" => {
                            match args.get(index + 1).and_then(|n| n.parse::<usize>().ok()) {
                                Some(count) => requests = count,
                                None => {
                                    eprintln!("xtask: --requests needs a number");
                                    return ExitCode::FAILURE;
                                }
                            }
                            index += 2;
                        }
                        other => {
                            eprintln!("xtask: unknown spike egress argument `{other}`");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                spike_egress::run(requests)
            }
            Some("hooks") => {
                let mut out = std::path::PathBuf::from("tests/fixtures/hooks");
                let mut index = 2;
                while index < args.len() {
                    match args[index].as_str() {
                        "--out" => match args.get(index + 1) {
                            Some(path) => {
                                out = std::path::PathBuf::from(path);
                                index += 2;
                            }
                            None => {
                                eprintln!("xtask: --out needs a directory");
                                return ExitCode::FAILURE;
                            }
                        },
                        other => {
                            eprintln!("xtask: unknown spike hooks argument `{other}`");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                spike_hooks::run(&out)
            }
            Some("inotify") => {
                let mut workloads = String::from("npm,cargo,editor");
                let mut dump_paths = false;
                let mut index = 2;
                while index < args.len() {
                    match args[index].as_str() {
                        "--workload" => {
                            workloads = args.get(index + 1).cloned().unwrap_or_default();
                            index += 2;
                        }
                        "--paths" => {
                            dump_paths = true;
                            index += 1;
                        }
                        other => {
                            eprintln!("xtask: unknown spike inotify argument `{other}`");
                            return ExitCode::FAILURE;
                        }
                    }
                }
                spike_inotify::run(&workloads, dump_paths)
            }
            Some(other) => {
                eprintln!("xtask: unknown spike `{other}`");
                usage();
                ExitCode::FAILURE
            }
            None => {
                eprintln!("xtask: spike needs a name (egress, hooks, inotify)");
                usage();
                ExitCode::FAILURE
            }
        },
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
    println!(
        "  check   fmt --check, clippy --all-targets -D warnings, test (same gates as CI), \
         then `runtime_wake_` and `idle_budget --release` under `scripts/no-agent.sh`"
    );
    println!(
        "  spike egress --requests 50                 short-connection attribution spike (T-090)"
    );
    println!("  spike hooks --out tests/fixtures/hooks/   live hook payloads + fail-open (T-091)");
    println!("  spike inotify --workload npm,cargo,editor   event-rate spike (T-094)");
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

    // T-246: an IDLE number read on a host with an agent on it is a WARM one, so these run where
    // no agent is visible. The wrapper exits 2 when the host cannot provide that; refusing is the
    // point, so a non-zero exit fails the gate instead of silently measuring the host.
    let wrapper = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|root| root.join("scripts/no-agent.sh"))
        .unwrap_or_else(|| std::path::PathBuf::from("scripts/no-agent.sh"));
    for (name, args) in NO_AGENT_GATES {
        println!(
            "==> {name}: {} cargo {} (no agent visible)",
            wrapper.display(),
            args.join(" ")
        );
        match Command::new(&wrapper).arg(&cargo).args(*args).status() {
            Ok(status) if status.success() => {}
            Ok(status) => {
                eprintln!(
                    "xtask: `{name}` gate failed ({status}); if the wrapper exited 2 the host \
                     cannot run without an agent visible"
                );
                return ExitCode::FAILURE;
            }
            Err(error) => {
                eprintln!("xtask: could not run `{}`: {error}", wrapper.display());
                return ExitCode::FAILURE;
            }
        }
    }

    println!("==> all gates passed");
    ExitCode::SUCCESS
}
