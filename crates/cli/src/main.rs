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

fn run(cli: Cli) -> Result<(), Box<dyn std::error::Error>> {
    let command = match cli.command {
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
