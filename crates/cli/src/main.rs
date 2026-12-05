//! `agenthound` — the command-line entry point.
//!
//! `config get/set/show` read and write the same typed schema the daemon and the app use
//! (ARCHITECTURE §11.4): there is no GUI-only state, and no second settings format.

use std::path::PathBuf;
use std::process::ExitCode;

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
        Ok(()) => ExitCode::SUCCESS,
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

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let command = match cli.command {
        Command::Up {
            headless,
            socket,
            sink,
            no_egress,
        } => return up(headless, socket, sink, no_egress),
        Command::Agents { home } => {
            let home = match home {
                Some(home) => home,
                None => std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .ok_or("HOME is not set")?,
            };
            let registry = Registry::from_installs(&scan_home(&home));
            print!("{}", render_agents(&registry));
            return Ok(());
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

    Ok(())
}
