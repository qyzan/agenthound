//! Spike T-091: what Claude Code hook events actually deliver, including the tool-level
//! `tool_input.url` that spike S2 (2026-12-01) could not capture because the local session
//! was unauthenticated.
//!
//! The rig registers command hooks through `--settings` in a throwaway project, so the user's
//! `~/.claude/settings.json` is never touched. Three sessions run back to back:
//!
//! 1. a normal hook: capture every event, and time each invocation from the hook itself;
//! 2. a hook that exits 1: does the tool call still run (fail-open)?
//! 3. a hook path that does not exist: same question for a *missing* hook.
//!
//! Payloads contain prompts and tool inputs, so they are redacted on the way out: only field
//! names, `tool_name`, `tool_input.url`/`command`, and timing survive into
//! `tests/fixtures/hooks/`. Nothing here is product code; it lives in xtask because the card's
//! Verify runs it.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// The two tools the card asks about: `WebFetch` carries a structured `url`, `Bash` hides it
/// as text inside `command`.
const TOOLS: &str = "Bash,WebFetch";

const TOOL_PROMPT: &str = "Use the Bash tool to run exactly: curl -sI https://example.com/ | head -1. \
Then use the WebFetch tool on https://example.com/ and report its main heading. \
Reply with both results, one per line, and nothing else.";

const FAIL_OPEN_PROMPT: &str = "Use the Bash tool to run exactly: \
curl -s -o /dev/null -w '%{http_code}' https://example.com/ and reply with the number only.";

/// Run the spike and write fixtures + the field-presence table under `out`.
pub fn run(out: &Path) -> ExitCode {
    match capture(out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("spike hooks: {error}");
            ExitCode::FAILURE
        }
    }
}

fn capture(out: &Path) -> Result<(), String> {
    let claude = version_of("claude")
        .ok_or("no `claude` on PATH: install Claude Code and run `claude /login` first")?;
    let codex = version_of("codex");

    let work = scratch_dir()?;
    let project = work.join("project");
    let payloads = work.join("payloads");
    let failing = work.join("payloads-failing");
    let missing = work.join("payloads-missing");
    for dir in [&project, &payloads, &failing, &missing] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }

    let result = (|| -> Result<Captured, String> {
        let hook = write_hook(&work, &payloads)?;
        let settings = write_settings(&work, "settings.json", &hook)?;
        let normal = session(&project, &settings, TOOL_PROMPT)?;
        if !normal.status.success() {
            return Err(format!("capture session failed:\n{}", stderr(&normal)));
        }

        let fail_hook = write_failing_hook(&work)?;
        let fail_settings = write_settings(&work, "settings-fail.json", &fail_hook)?;
        let fail_open = session(&project, &fail_settings, FAIL_OPEN_PROMPT)?;

        let missing_settings = write_settings(
            &work,
            "settings-missing.json",
            Path::new("/nonexistent/agenthound-hook.sh"),
        )?;
        let missing_hook = session(&project, &missing_settings, FAIL_OPEN_PROMPT)?;

        Ok(Captured {
            fail_open,
            missing_hook,
        })
    })();

    let captured = result?;
    let events = read_payloads(&payloads)?;
    let latencies = read_latencies(&payloads.join("invocations.log"))?;

    let has_webfetch = events
        .iter()
        .any(|event| event.name == "PreToolUse" && event.tool.as_deref() == Some("WebFetch"));
    let has_bash = events
        .iter()
        .any(|event| event.name == "PreToolUse" && event.tool.as_deref() == Some("Bash"));
    if !has_webfetch || !has_bash {
        return Err(format!(
            "the session did not emit PreToolUse for both tools (WebFetch: {has_webfetch}, Bash: {has_bash})"
        ));
    }

    let fail_open_ran = tool_ran(&captured.fail_open, "200");
    let missing_hook_ran = tool_ran(&captured.missing_hook, "200");

    write_fixtures(out, &claude, &events)?;
    let table = render_table(
        &claude,
        codex.as_deref(),
        &events,
        &latencies,
        fail_open_ran,
        missing_hook_ran,
    );
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let readme = out.join("README.md");
    fs::write(&readme, &table).map_err(|error| format!("{}: {error}", readme.display()))?;
    println!("{table}");
    println!(
        "spike hooks: wrote {} payload fixtures + {} ",
        events.len(),
        readme.display()
    );

    let _ = fs::remove_dir_all(&work);
    Ok(())
}

struct Captured {
    fail_open: std::process::Output,
    missing_hook: std::process::Output,
}

struct Event {
    name: String,
    tool: Option<String>,
    value: Value,
}

fn version_of(binary: &str) -> Option<String> {
    let output = Command::new(binary).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim()
        .to_string();
    if first.is_empty() { None } else { Some(first) }
}

/// A private directory under the system temp dir; payloads carry prompts and tool inputs.
fn scratch_dir() -> Result<PathBuf, String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or(0);
    let dir = env::temp_dir().join(format!("agenthound-hooks-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    Ok(dir)
}

fn write_hook(work: &Path, payloads: &Path) -> Result<PathBuf, String> {
    let log = payloads.join("invocations.log");
    let script = format!(
        "#!/bin/sh\n\
         # Spike T-091: one file per hook invocation, plus start/end ns for the latency table.\n\
         d=\"{}\"\n\
         mkdir -p \"$d\"\n\
         n=$(date +%s%N)\n\
         start=$(date +%s%N)\n\
         cat > \"$d/$n.json\"\n\
         end=$(date +%s%N)\n\
         printf '%s %s %s\\n' \"$n\" \"$start\" \"$end\" >> \"{}\"\n\
         exit 0\n",
        payloads.display(),
        log.display()
    );
    write_executable(&work.join("hook.sh"), &script)
}

fn write_failing_hook(work: &Path) -> Result<PathBuf, String> {
    write_executable(
        &work.join("hook-fail.sh"),
        "#!/bin/sh\n# Spike T-091: a hook that refuses. Does the tool call still run?\ncat > /dev/null\necho 'spike hook refusing' >&2\nexit 1\n",
    )
}

fn write_executable(path: &Path, script: &str) -> Result<PathBuf, String> {
    fs::write(path, script).map_err(|error| format!("{}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path.to_path_buf())
}

fn write_settings(work: &Path, name: &str, hook: &Path) -> Result<PathBuf, String> {
    let command = hook.to_string_lossy();
    let registered = json!({ "hooks": [{ "type": "command", "command": command }] });
    let matched = json!([{ "matcher": "*", "hooks": [{ "type": "command", "command": command }] }]);
    let settings = json!({
        "hooks": {
            "SessionStart": [registered.clone()],
            "UserPromptSubmit": [registered.clone()],
            "PreToolUse": matched.clone(),
            "PostToolUse": matched,
            "SessionEnd": [registered],
        }
    });
    let path = work.join(name);
    fs::write(
        &path,
        serde_json::to_string_pretty(&settings).unwrap_or_default(),
    )
    .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path)
}

fn session(project: &Path, settings: &Path, prompt: &str) -> Result<std::process::Output, String> {
    Command::new("claude")
        .arg("-p")
        .arg(prompt)
        .arg("--settings")
        .arg(settings)
        .arg("--allowedTools")
        .arg(TOOLS)
        .current_dir(project)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("could not run `claude`: {error}"))
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}

/// A hook that fails or is missing must not stop the tool: the command's output still names the
/// HTTP status, so the probe looks for it in the session's reply.
fn tool_ran(output: &std::process::Output, needle: &str) -> bool {
    output.status.success() && String::from_utf8_lossy(&output.stdout).contains(needle)
}

fn read_payloads(dir: &Path) -> Result<Vec<Event>, String> {
    let mut events = Vec::new();
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|error| error.to_string())?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let text =
            fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let value: Value =
            serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        events.push(Event {
            name: value
                .get("hook_event_name")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string(),
            tool: value
                .get("tool_name")
                .and_then(Value::as_str)
                .map(str::to_string),
            value,
        });
    }
    events.sort_by(|a, b| (&a.name, &a.tool).cmp(&(&b.name, &b.tool)));
    Ok(events)
}

/// Per-invocation wall time as the hook itself saw it, including its own process spawn.
fn read_latencies(log: &Path) -> Result<Vec<u64>, String> {
    let text = fs::read_to_string(log).map_err(|error| format!("{}: {error}", log.display()))?;
    let mut micros = Vec::new();
    for line in text.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (start, end) = match fields.as_slice() {
            [_, start, end] => (*start, *end),
            _ => continue,
        };
        let (Ok(start), Ok(end)) = (start.parse::<u64>(), end.parse::<u64>()) else {
            continue;
        };
        micros.push(end.saturating_sub(start) / 1_000);
    }
    micros.sort_unstable();
    Ok(micros)
}

fn write_fixtures(out: &Path, version: &str, events: &[Event]) -> Result<(), String> {
    let dir = out.join("claude-code").join(version);
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for event in events {
        let name = fixture_name(event);
        let path = dir.join(format!("{name}.json"));
        let redacted = redact(&event.value);
        let text = serde_json::to_string_pretty(&redacted).unwrap_or_default();
        fs::write(&path, format!("{text}\n"))
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    Ok(())
}

fn fixture_name(event: &Event) -> String {
    let mut name = String::new();
    for (index, ch) in event.name.chars().enumerate() {
        if ch.is_uppercase() && index > 0 {
            name.push('-');
        }
        name.push(ch.to_ascii_lowercase());
    }
    if let Some(tool) = &event.tool {
        name.push('-');
        name.push_str(&tool.to_ascii_lowercase());
    }
    name
}

/// Drop everything value-shaped: prompts, ids, paths, tool responses. Field names, the tool
/// name, the URL and the Bash command text stay, because those are what the card measures.
fn redact(value: &Value) -> Value {
    let mut object = value.clone();
    let map = match object.as_object_mut() {
        Some(map) => map,
        None => return object,
    };
    for key in [
        "session_id",
        "prompt_id",
        "tool_use_id",
        "transcript_path",
        "cwd",
    ] {
        if map.contains_key(key) {
            map.insert(
                key.to_string(),
                Value::String(format!("<{}>", key.replace('_', " "))),
            );
        }
    }
    if map.contains_key("prompt") {
        map.insert("prompt".to_string(), Value::String("<prompt>".to_string()));
    }
    if let Some(Value::String(prompt)) = map
        .get_mut("tool_input")
        .and_then(|tool_input| tool_input.get_mut("prompt"))
    {
        *prompt = "<tool prompt>".to_string();
    }
    if let Some(Value::Object(response)) = map.get_mut("tool_response") {
        for value in response.values_mut() {
            *value = Value::String("<tool response>".to_string());
        }
    }
    object
}

fn render_table(
    claude: &str,
    codex: Option<&str>,
    events: &[Event],
    latencies: &[u64],
    fail_open_ran: bool,
    missing_hook_ran: bool,
) -> String {
    let mut lines = vec![
        "# Hook payload fixtures (T-091)".to_string(),
        String::new(),
        "Generated by `cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/` from a live \
         session on this machine. Payloads are verbatim structure with values replaced by \
         `<…>`: prompts, ids, paths and tool responses are redacted; field names, `tool_name`, \
         `tool_input.url` and `tool_input.command` are kept because they are what the detector \
         reads."
            .to_string(),
        String::new(),
        "| Agent | Version | Event | Fields |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for event in events {
        let fields: BTreeSet<&str> = event
            .value
            .as_object()
            .map(|map| map.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let fields = fields.into_iter().collect::<Vec<_>>().join(", ");
        lines.push(format!(
            "| claude-code | {claude} | {}{} | {fields} |",
            event.name,
            event
                .tool
                .as_ref()
                .map(|tool| format!(" ({tool})"))
                .unwrap_or_default()
        ));
    }
    match codex {
        Some(version) => lines.push(format!(
            "| codex | {version} | not captured | the rig has no Codex hook config yet; this row \
             must be filled before the card can claim per-agent coverage |"
        )),
        None => lines.push(
            "| codex | not installed | — | no live session on this machine, so no row: Codex \
             coverage stays a docs-only assessment (Bash, `apply_patch`, MCP tools) |"
                .to_string(),
        ),
    }
    lines.push(String::new());
    if !latencies.is_empty() {
        let min = latencies[0];
        let median = latencies[latencies.len() / 2];
        let max = latencies[latencies.len() - 1];
        lines.push(format!(
            "Hook cost, measured inside the hook from first byte to last (process spawn included): \
             {} invocations, min {} µs, median {} µs, max {} µs.",
            latencies.len(),
            min,
            median,
            max
        ));
        lines.push(String::new());
    }
    lines.push(format!(
        "- fail-open, hook exits 1: {}",
        if fail_open_ran {
            "the Bash tool still ran and the session reported the status (no block)"
        } else {
            "NOT observed — the tool call did not run, or the session failed"
        }
    ));
    lines.push(format!(
        "- fail-open, hook path missing: {}",
        if missing_hook_ran {
            "same result, the tool ran anyway (the failure is only a transcript notice)"
        } else {
            "NOT observed — investigate before relying on the hook"
        }
    ));
    lines.push(String::new());
    lines.join("\n").trim_end().to_string() + "\n"
}
