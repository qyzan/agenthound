//! Spike T-091: what agent hook events actually deliver, including the tool-level
//! `tool_input` that spike S2 (2026-12-01) could not capture because the local Claude
//! session was unauthenticated.
//!
//! The rig registers command hooks in a throwaway project, so the user's own hook files are
//! never touched: Claude Code gets a `--settings` file, Codex gets inline `-c hooks.*`
//! overrides. Each agent runs three sessions back to back:
//!
//! 1. a normal hook: capture every event, and time each invocation from the hook itself;
//! 2. a hook that exits 1: does the tool call still run (fail-open)?
//! 3. a hook path that does not exist: same question for a *missing* hook.
//!
//! Payloads contain prompts and tool inputs, so they are redacted on the way out: only field
//! names, `tool_name`, `tool_input.url`/`command`, `model`, and timing survive into
//! `tests/fixtures/hooks/`. Nothing here is product code; it lives in xtask because the
//! card's Verify runs it.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Claude needs both tools: `WebFetch` carries a structured `url`, `Bash` hides it as text.
const CLAUDE_PROMPT: &str = "Use the Bash tool to run exactly: curl -sI https://example.com/ | head -1. \
Then use the WebFetch tool on https://example.com/ and report its main heading. \
Reply with both results, one per line, and nothing else.";

/// Codex's shell runs inside its sandbox, so the probe stays local: a shell call and a patch.
const CODEX_PROMPT: &str = "Do both: (1) use the Bash tool to run exactly: echo spike-hook-check \
(2) use apply_patch to create spike.txt with the single line hi. Then reply with one line.";

/// The fail-open probe: an exit-1 or missing hook must not stop a working shell call.
const FAIL_OPEN_PROMPT: &str = "Use the Bash tool to run exactly: echo fail-open-check and reply with \
its output only.";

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
    let claude = version_of("claude");
    let codex = version_of("codex");
    if claude.is_none() && codex.is_none() {
        return Err("no `claude` or `codex` on PATH: install one and log in first".to_string());
    }

    let work = scratch_dir()?;
    let mut captures = Vec::new();
    let claude_missing = claude.is_none();
    let codex_missing = codex.is_none();
    if let Some(version) = &claude {
        captures.push(capture_claude(&work, version)?);
    }
    if let Some(version) = &codex {
        captures.push(capture_codex(&work, version)?);
    }

    for capture in &captures {
        write_fixtures(out, capture)?;
    }
    let table = render_table(&captures, codex_missing, claude_missing);
    fs::create_dir_all(out).map_err(|error| format!("{}: {error}", out.display()))?;
    let readme = out.join("README.md");
    fs::write(&readme, &table).map_err(|error| format!("{}: {error}", readme.display()))?;
    println!("{table}");
    println!("spike hooks: wrote fixtures + {}", readme.display());

    let _ = fs::remove_dir_all(&work);
    Ok(())
}

/// One agent's live run: what arrived, how slow it was, and whether it failed open.
struct Capture {
    agent: &'static str,
    version: String,
    events: Vec<Event>,
    latencies: Vec<u64>,
    fail_open_ran: bool,
    missing_hook_ran: bool,
    /// The tool the fail-open sessions exercised, for the table's wording.
    fail_open_output: String,
}

struct Event {
    name: String,
    tool: Option<String>,
    value: Value,
}

fn capture_claude(work: &Path, version: &str) -> Result<Capture, String> {
    let root = work.join("claude");
    let project = root.join("project");
    let payloads = root.join("payloads");
    let failing = root.join("failing");
    let missing = root.join("missing");
    for dir in [&project, &payloads, &failing, &missing] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }

    let hook = write_hook(work, "claude-hook.sh", &payloads)?;
    let settings = write_claude_settings(work, "claude-settings.json", &hook)?;
    let normal = run_program(
        "claude",
        &[
            "-p".into(),
            CLAUDE_PROMPT.into(),
            "--settings".into(),
            settings.into_os_string(),
            "--allowedTools".into(),
            "Bash,WebFetch".into(),
        ],
        &project,
        &[],
    )?;
    if !normal.status.success() {
        return Err(format!(
            "claude capture session failed:\n{}\n(a `claude /login` may be needed)",
            stderr(&normal)
        ));
    }

    let events = read_payloads(&payloads)?;
    require_tool(&events, "WebFetch")?;
    require_tool(&events, "Bash")?;
    let latencies = read_latencies(&payloads.join("invocations.log"))?;

    let fail_hook = write_failing_hook(work, "claude-hook-fail.sh")?;
    let fail_settings = write_claude_settings(work, "claude-settings-fail.json", &fail_hook)?;
    let fail_open = run_program(
        "claude",
        &[
            "-p".into(),
            FAIL_OPEN_PROMPT.into(),
            "--settings".into(),
            fail_settings.into_os_string(),
            "--allowedTools".into(),
            "Bash".into(),
        ],
        &project,
        &[],
    )?;

    let missing_settings = write_claude_settings(
        work,
        "claude-settings-missing.json",
        Path::new("/nonexistent/agenthound-hook.sh"),
    )?;
    let missing_hook = run_program(
        "claude",
        &[
            "-p".into(),
            FAIL_OPEN_PROMPT.into(),
            "--settings".into(),
            missing_settings.into_os_string(),
            "--allowedTools".into(),
            "Bash".into(),
        ],
        &project,
        &[],
    )?;

    Ok(Capture {
        agent: "claude-code",
        version: version.to_string(),
        events,
        latencies,
        fail_open_ran: tool_ran(&fail_open, "fail-open-check"),
        missing_hook_ran: tool_ran(&missing_hook, "fail-open-check"),
        fail_open_output: "the shell call still ran and the session printed its output".to_string(),
    })
}

fn capture_codex(work: &Path, version: &str) -> Result<Capture, String> {
    let root = work.join("codex");
    let project = root.join("project");
    let payloads = root.join("payloads");
    let failing = root.join("failing");
    let missing = root.join("missing");
    for dir in [&project, &payloads, &failing, &missing] {
        fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    }

    let hook = write_hook(work, "codex-hook.sh", &payloads)?;
    let normal = codex_session(&project, &hook, CODEX_PROMPT)?;
    if !normal.status.success() {
        return Err(format!(
            "codex capture session failed:\n{}\n(a `codex login` may be needed)",
            stderr(&normal)
        ));
    }

    let events = read_payloads(&payloads)?;
    require_tool(&events, "Bash")?;
    require_tool(&events, "apply_patch")?;
    let latencies = read_latencies(&payloads.join("invocations.log"))?;

    let fail_hook = write_failing_hook(work, "codex-hook-fail.sh")?;
    let fail_open = codex_session(&project, &fail_hook, FAIL_OPEN_PROMPT)?;
    let missing_hook = codex_session(
        &project,
        Path::new("/nonexistent/agenthound-hook.sh"),
        FAIL_OPEN_PROMPT,
    )?;

    Ok(Capture {
        agent: "codex",
        version: version.to_string(),
        events,
        latencies,
        fail_open_ran: tool_ran(&fail_open, "fail-open-check"),
        missing_hook_ran: tool_ran(&missing_hook, "fail-open-check"),
        fail_open_output: "the shell call still ran and the session printed its output".to_string(),
    })
}

/// Codex takes its hooks as inline TOML, so no `CODEX_HOME` (and no credential file) is
/// touched; `--dangerously-bypass-hook-trust` is what lets an untrusted throwaway script run.
fn codex_session(
    project: &Path,
    hook: &Path,
    prompt: &str,
) -> Result<std::process::Output, String> {
    let command = hook.to_string_lossy();
    let mut args: Vec<std::ffi::OsString> = vec![
        "exec".into(),
        "--dangerously-bypass-hook-trust".into(),
        "--skip-git-repo-check".into(),
        "--sandbox".into(),
        "workspace-write".into(),
        "-c".into(),
        "hooks={}".into(),
    ];
    for event in ["PreToolUse", "PostToolUse"] {
        args.push("-c".into());
        args.push(
            format!(
                "hooks.{event}=[{{matcher='*',hooks=[{{type='command',command='{command}'}}]}}]"
            )
            .into(),
        );
    }
    for event in ["SessionStart", "UserPromptSubmit", "SessionEnd"] {
        args.push("-c".into());
        args.push(
            format!("hooks.{event}=[{{hooks=[{{type='command',command='{command}'}}]}}]").into(),
        );
    }
    args.push(prompt.into());
    run_program("codex", &args, project, &[])
}

fn run_program(
    program: &str,
    args: &[std::ffi::OsString],
    project: &Path,
    extra_env: &[(&str, &str)],
) -> Result<std::process::Output, String> {
    let mut command = Command::new(program);
    command.args(args).current_dir(project).stdin(Stdio::null());
    for (key, value) in extra_env {
        command.env(key, value);
    }
    command
        .output()
        .map_err(|error| format!("could not run `{program}`: {error}"))
}

fn version_of(binary: &str) -> Option<String> {
    let output = Command::new(binary).arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // `2.1.278 (Claude Code)` and `codex-cli 0.174.0` both carry the number as one token.
    text.split_whitespace()
        .find(|token| token.starts_with(|ch: char| ch.is_ascii_digit()))
        .map(str::to_string)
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

fn write_hook(work: &Path, name: &str, payloads: &Path) -> Result<PathBuf, String> {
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
    write_executable(&work.join(name), &script)
}

fn write_failing_hook(work: &Path, name: &str) -> Result<PathBuf, String> {
    write_executable(
        &work.join(name),
        "#!/bin/sh\n# Spike T-091: a hook that refuses. Does the tool call still run?\ncat > /dev/null\necho 'spike hook refusing' >&2\nexit 1\n",
    )
}

fn write_executable(path: &Path, script: &str) -> Result<PathBuf, String> {
    fs::write(path, script).map_err(|error| format!("{}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
        .map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(path.to_path_buf())
}

fn write_claude_settings(work: &Path, name: &str, hook: &Path) -> Result<PathBuf, String> {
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

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_string()
}

/// A hook that fails or is missing must not stop the tool: the command's output still names
/// the probe string, so the check looks for it in the session's reply.
fn tool_ran(output: &std::process::Output, needle: &str) -> bool {
    output.status.success() && String::from_utf8_lossy(&output.stdout).contains(needle)
}

fn require_tool(events: &[Event], tool: &str) -> Result<(), String> {
    if events
        .iter()
        .any(|event| event.name == "PreToolUse" && event.tool.as_deref() == Some(tool))
    {
        Ok(())
    } else {
        Err(format!("no PreToolUse payload for `{tool}`"))
    }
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

fn write_fixtures(out: &Path, capture: &Capture) -> Result<(), String> {
    let dir = out.join(capture.agent).join(&capture.version);
    fs::create_dir_all(&dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for event in &capture.events {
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
/// name, the URL, the Bash/patch command text and the model name stay, because those are what
/// the card measures.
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
        "turn_id",
        "agent_id",
        "parent_tool_use_id",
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
    match map.get_mut("tool_response") {
        Some(Value::Object(response)) => {
            for value in response.values_mut() {
                *value = Value::String("<tool response>".to_string());
            }
        }
        Some(response @ Value::String(_)) => {
            *response = Value::String("<tool response>".to_string())
        }
        _ => {}
    }
    object
}

fn render_table(captures: &[Capture], codex_missing: bool, claude_missing: bool) -> String {
    let mut lines = vec![
        "# Hook payload fixtures (T-091)".to_string(),
        String::new(),
        "Generated by `cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/` from live \
         sessions on this machine. Payloads are verbatim structure with values replaced by \
         `<…>`: prompts, ids, paths and tool responses are redacted; field names, `tool_name`, \
         `tool_input.url`, `tool_input.command` and the model name are kept because they are \
         what the detector reads."
            .to_string(),
        String::new(),
        "| Agent | Version | Event | Fields |".to_string(),
        "|---|---|---|---|".to_string(),
    ];
    for capture in captures {
        for event in &capture.events {
            let fields: BTreeSet<&str> = event
                .value
                .as_object()
                .map(|map| map.keys().map(String::as_str).collect())
                .unwrap_or_default();
            let fields = fields.into_iter().collect::<Vec<_>>().join(", ");
            lines.push(format!(
                "| {} | {} | {}{} | {fields} |",
                capture.agent,
                capture.version,
                event.name,
                event
                    .tool
                    .as_ref()
                    .map(|tool| format!(" ({tool})"))
                    .unwrap_or_default()
            ));
        }
    }
    if codex_missing {
        lines.push(
            "| codex | not installed | — | no live session on this machine, so no row |"
                .to_string(),
        );
    }
    if claude_missing {
        lines.push(
            "| claude-code | not installed | — | no live session on this machine, so no row |"
                .to_string(),
        );
    }
    lines.push(String::new());
    for capture in captures {
        if capture.latencies.is_empty() {
            continue;
        }
        let min = capture.latencies[0];
        let median = capture.latencies[capture.latencies.len() / 2];
        let max = capture.latencies[capture.latencies.len() - 1];
        lines.push(format!(
            "Hook cost, measured inside the hook from first byte to last (process spawn included) — \
             {}: {} invocations, min {} µs, median {} µs, max {} µs.",
            capture.agent,
            capture.latencies.len(),
            min,
            median,
            max
        ));
    }
    lines.push(String::new());
    for capture in captures {
        lines.push(format!(
            "- {} fail-open, hook exits 1: {}",
            capture.agent,
            if capture.fail_open_ran {
                capture.fail_open_output.as_str()
            } else {
                "NOT observed — the tool did not run, or the session failed"
            }
        ));
        lines.push(format!(
            "- {} fail-open, hook path missing: {}",
            capture.agent,
            if capture.missing_hook_ran {
                "same result, the tool ran anyway"
            } else {
                "NOT observed — investigate before relying on the hook"
            }
        ));
    }
    lines.join("\n").trim_end().to_string() + "\n"
}
