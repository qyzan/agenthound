//! `agenthound` — the command-line entry point.
//!
//! `config get/set/show` read and write the same typed schema the daemon and the app use
//! (ARCHITECTURE §11.4): there is no GUI-only state, and no second settings format.

use std::path::{Path, PathBuf};
use std::process::{Command as Process, ExitCode, Stdio};

use agenthound_core::ipc::Request;
use agenthound_core::settings::{Document, Settings, config_path};
use clap::{Parser, Subcommand};
use inventory::{Registry, scan_home};

#[derive(Parser)]
#[command(
    name = "agenthound",
    version,
    about = "Local-first runtime monitor for AI coding agents"
)]
struct Cli {
    /// Config file to use instead of $XDG_CONFIG_HOME/agenthound/config.toml.
    #[arg(long, global = true, value_name = "PATH")]
    config: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Print the resolved agent registry: family, path, version, shadow flag.
    Agents {
        /// Home directory to scan instead of `$HOME` (fixtures use this).
        #[arg(long, value_name = "PATH")]
        home: Option<PathBuf>,
    },
    /// Read and write settings (`docs/desktop.md` §3).
    Config {
        #[command(subcommand)]
        command: ConfigCommand,
    },
    /// Install, inspect and remove the terminal wrapper (ADR-0012).
    Wrapper {
        #[command(subcommand)]
        command: WrapperCommand,
    },
    /// Start an agent under agenthound, recorded as `proxied` (ADR-0012 §1).
    Run {
        /// The agent and its arguments: everything after `--`, unparsed.
        #[arg(last = true, required = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Run the monitor without a UI (`docs/alerting.md` §2).
    Up {
        /// Required: the desktop window is launched by the app, not by this command.
        #[arg(long)]
        headless: bool,
        /// IPC socket path instead of `$AGENTHOUNDD_SOCKET` or the runtime default.
        #[arg(long, value_name = "PATH")]
        socket: Option<PathBuf>,
        /// Comma-separated sinks to deliver to: `file`, `slack`, `telegram`, `webhook`.
        #[arg(long, value_name = "LIST")]
        sink: Option<String>,
        /// Cut egress: every remote sink and the heartbeat stay off; only `file` remains.
        #[arg(long = "no-egress")]
        no_egress: bool,
    },
}

#[derive(Subcommand)]
enum WrapperCommand {
    /// What is installed right now, from the shell files themselves.
    Status,
    /// Write the shell block and the PATH shim (needs --yes: it edits your shell config).
    Install {
        /// The confirmation ADR-0012 §4 requires; the app's button is the other one.
        #[arg(long)]
        yes: bool,
        /// Wrap this binary instead of every agent the registry knows (repeatable).
        #[arg(long = "family", value_name = "NAME")]
        family: Vec<String>,
    },
    /// Delete the block and the shims install wrote. Idempotent.
    Remove,
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// Print one effective value.
    Get { key: String },
    /// Set one key. The value is parsed as TOML, falling back to a plain string.
    Set { key: String, value: String },
    /// Print the effective settings as TOML.
    Show,
    /// Print the JSON Schema generated from the settings type.
    Schema,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("agenthound: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The registry as one stable table: one row per install, sorted by family and path, no
/// timestamp or host in the output. An empty registry prints nothing at all.
fn render_agents(registry: &Registry) -> String {
    let rows: Vec<(&str, String, &str, bool)> = registry
        .entries
        .iter()
        .filter_map(|entry| {
            let family = entry.family.as_deref()?;
            Some((
                family,
                entry.path.display().to_string(),
                entry.version.as_deref().unwrap_or("-"),
                entry.shadow,
            ))
        })
        .collect();
    if rows.is_empty() {
        return String::new();
    }

    let family_width = rows.iter().map(|row| row.0.len()).max().unwrap_or(0);
    let path_width = rows.iter().map(|row| row.1.len()).max().unwrap_or(0);
    let mut out = format!(
        "{:<family_width$}  {:<path_width$}  {:<7}  {}\n",
        "FAMILY", "PATH", "VERSION", "SHADOW"
    );
    for (family, path, version, shadow) in rows {
        out.push_str(&format!(
            "{family:<family_width$}  {path:<path_width$}  {version:<7}  {}\n",
            if shadow { "yes" } else { "no" }
        ));
    }
    out
}

/// The sinks `--sink` accepts (`docs/alerting.md` §3); an unknown name is refused below.
const KNOWN_SINKS: [&str; 4] = ["file", "slack", "telegram", "webhook"];

/// `agenthound up --headless`: the daemon run loop, in this process.
///
/// The systemd unit in `contrib/` calls exactly this, so a socket that cannot bind has to fail
/// the unit instead of leaving a running process with no way to be observed (T-131).
fn up(
    headless: bool,
    socket: Option<PathBuf>,
    sink: Option<String>,
    no_egress: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    if !headless {
        return Err("up needs --headless: the desktop window belongs to the app".into());
    }
    let mut sinks: Vec<String> = Vec::new();
    if let Some(list) = &sink {
        for name in list
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            if !KNOWN_SINKS.contains(&name) {
                return Err(format!(
                    "unknown sink `{name}`; known sinks: {}",
                    KNOWN_SINKS.join(", ")
                )
                .into());
            }
            sinks.push(name.to_string());
        }
        if sinks.is_empty() {
            return Err("--sink needs at least one sink name".into());
        }
    }

    let mut config = daemon::RunConfig::from_env();
    if no_egress {
        config.no_egress = true;
    }
    config.sinks = sinks;
    if let Some(path) = socket {
        config.socket_path = Some(path);
    }
    // The unit's readiness signal: no socket, no service.
    config.socket_required = true;

    let report = daemon::run(&config)?;
    eprintln!("agenthound: ingested {} events", report.appended);
    Ok(())
}

fn run(cli: Cli) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let command = match cli.command {
        Command::Up {
            headless,
            socket,
            sink,
            no_egress,
        } => {
            up(headless, socket, sink, no_egress)?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Run { command } => return Ok(run_agent(command)),
        Command::Wrapper { command } => {
            wrapper_command(command)?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Agents { home } => {
            let home = match home {
                Some(home) => home,
                None => std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .ok_or("HOME is not set")?,
            };
            let registry = Registry::from_installs(&scan_home(&home));
            print!("{}", render_agents(&registry));
            return Ok(ExitCode::SUCCESS);
        }
        Command::Config { command } => command,
    };
    let path = match cli.config {
        Some(path) => path,
        None => config_path()?,
    };

    match command {
        ConfigCommand::Show => {
            let settings = Document::load(&path)?.effective()?;
            eprintln!(
                "# {}{}",
                path.display(),
                if path.exists() {
                    ""
                } else {
                    " (missing; built-in defaults)"
                }
            );
            print!("{}", settings.to_toml_string()?);
        }
        ConfigCommand::Get { key } => {
            let settings = Document::load(&path)?.effective()?;
            let value = settings
                .get_rendered(&key)
                .ok_or_else(|| format!("no such key: {key}"))?;
            println!("{value}");
        }
        ConfigCommand::Set { key, value } => {
            let mut document = Document::load(&path)?;
            document.set(&key, &value)?;
            document.save(&path)?;

            let settings = document.effective()?;
            println!(
                "{} = {}",
                key,
                settings.get_rendered(&key).unwrap_or_default()
            );
        }
        ConfigCommand::Schema => {
            println!("{}", Settings::json_schema_pretty()?);
        }
    }

    Ok(ExitCode::SUCCESS)
}

/// One call over the daemon's socket, with the token next to it (`docs/desktop.md` §5). The
/// message when there is no daemon is the same one `run` prints, so a user meets it once.
fn daemon_call(method: &str, args: serde_json::Value) -> Result<serde_json::Value, String> {
    let socket = daemon::socket_path();
    let token = agenthound_core::ipc::read_token(&socket).ok_or_else(|| {
        format!(
            "no daemon is running on {}; start one with `agenthound up --headless`",
            socket.display()
        )
    })?;
    let answer = agenthound_core::ipc::request(
        &socket,
        &Request {
            method: method.to_string(),
            token: Some(token),
            args: Some(args),
        },
    )
    .map_err(|error| format!("{method}: {error}"))?;
    if !answer.ok {
        return Err(answer.error.unwrap_or_else(|| format!("{method} failed")));
    }
    Ok(answer.result.unwrap_or(serde_json::Value::Null))
}

/// ADR-0012 §1: start the agent under this process, claim the session, mirror its status.
fn run_agent(command: Vec<String>) -> ExitCode {
    let Some(program) = command.first() else {
        eprintln!("agenthound: run needs a command after `--`, e.g. `agenthound run -- claude`");
        return ExitCode::from(2);
    };

    // The daemon has to be there before anything is started: a session that cannot be recorded
    // must not run, and the refusal names the command that fixes it (ADR-0012 §1 item 1).
    if agenthound_core::ipc::read_token(daemon::socket_path()).is_none() {
        eprintln!(
            "agenthound: no daemon is running on {}; start one with `agenthound up --headless`",
            daemon::socket_path().display()
        );
        return ExitCode::from(3);
    }

    let layout = daemon::wrapper::Layout::from_env();
    let Some(binary) = resolve(program, &layout.shim_dir) else {
        eprintln!("agenthound: {program}: no such executable on PATH");
        return ExitCode::from(127);
    };

    // The id goes into the child's environment, so it is minted here and the daemon is told about
    // it after the spawn — the row and the process name the same thing from the first second.
    let id = format!(
        "wrapped-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0)
    );

    let mut child = match Process::new(&binary)
        .args(&command[1..])
        .env("AGENTHOUND_SESSION", &id)
        .env("AGENTHOUND_WRAPPER", "1")
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            eprintln!("agenthound: {}: {error}", binary.display());
            return ExitCode::from(126);
        }
    };

    let family = family_for(program);
    let opened = daemon_call(
        "session.open",
        serde_json::json!({
            "id": id,
            "pid": child.id(),
            "family": family,
            "argv0": binary.display().to_string(),
        }),
    );
    if let Err(error) = opened {
        // Nothing is recorded, so nothing may run: the wrapper exists to make the session
        // observable, and an unobservable one is exactly what it promises not to start.
        let _ = child.kill();
        let _ = child.wait();
        eprintln!("agenthound: {error}");
        return ExitCode::from(3);
    }

    let status = child.wait();
    let _ = daemon_call("session.close", serde_json::json!({ "id": id }));

    match status {
        Ok(status) => match status.code() {
            Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
            None => {
                #[cfg(unix)]
                {
                    use std::os::unix::process::ExitStatusExt;
                    let signal = status.signal().unwrap_or(0);
                    ExitCode::from(u8::try_from(128 + signal).unwrap_or(1))
                }
                #[cfg(not(unix))]
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            eprintln!("agenthound: waiting for {program} failed: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The real binary: the shim directory is skipped, or `agenthound run -- claude` would launch
/// itself forever (ADR-0012 §1 item 2).
fn resolve(program: &str, shim_dir: &Path) -> Option<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .filter(|dir| dir.as_path() != shim_dir)
        .map(|dir| dir.join(program))
        .find(|candidate| executable(candidate))
}

#[cfg(unix)]
fn executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn executable(path: &Path) -> bool {
    path.is_file()
}

/// The registry's family for this binary, or the basename when the registry does not know it.
fn family_for(program: &str) -> String {
    let base = program.rsplit('/').next().unwrap_or(program);
    inventory::signature::default_signatures()
        .into_iter()
        .find(|signature| signature.binaries.iter().any(|binary| binary == base))
        .map(|signature| signature.family)
        .unwrap_or_else(|| base.to_string())
}

/// `agenthound wrapper status|install|remove` (ADR-0012 §3–§4): the daemon owns the files, so the
/// app and the terminal cannot disagree about what is installed.
fn wrapper_command(command: WrapperCommand) -> Result<(), Box<dyn std::error::Error>> {
    match command {
        WrapperCommand::Status => {
            let report = daemon_call("wrapper.status", serde_json::json!({}))?;
            print_wrapper(&report);
        }
        WrapperCommand::Install { yes, family } => {
            let mut args = serde_json::json!({ "confirm": yes });
            if !family.is_empty() {
                args["families"] = serde_json::json!(family);
            }
            let report = daemon_call("wrapper.install", args)?;
            print_wrapper(&report);
        }
        WrapperCommand::Remove => {
            let report = daemon_call("wrapper.remove", serde_json::json!({}))?;
            print_wrapper(&report);
        }
    }
    Ok(())
}

/// One line per fact, no colour: the same words the Settings row shows.
fn print_wrapper(report: &serde_json::Value) {
    let installed = report["installed"].as_bool().unwrap_or(false);
    println!(
        "wrapper: {} (shell: {})",
        if installed {
            "installed"
        } else {
            "not installed"
        },
        report["shell"].as_str().unwrap_or("unknown")
    );
    if let Some(files) = report["files"].as_array() {
        for file in files {
            println!(
                "  {}: {}",
                file["path"].as_str().unwrap_or("-"),
                if file["block"].as_bool().unwrap_or(false) {
                    "block present"
                } else {
                    "no block"
                }
            );
        }
    }
    println!(
        "  shims: {} ({})",
        report["shim_dir"].as_str().unwrap_or("-"),
        report["families"]
            .as_array()
            .map(|families| families
                .iter()
                .filter_map(|family| family.as_str())
                .collect::<Vec<_>>()
                .join(", "))
            .unwrap_or_default()
    );
}
