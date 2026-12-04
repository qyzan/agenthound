# Spike S2 — Claude Code hook payloads (T-091a)

The capture is automated now:

    cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/

It runs three live `claude -p` sessions in a throwaway project, with hooks registered through
`--settings` so the user's own `~/.claude/settings.json` is never touched:

1. a normal hook that writes one file per invocation and logs start/end ns;
2. a hook that exits 1 — does the tool call still run?
3. a hook path that does not exist — same question for a missing hook.

It then redacts the payloads (prompts, ids, paths and tool responses become `<…>`; field
names, `tool_name`, `tool_input.url` and `tool_input.command` stay), writes one fixture per
event and tool under `tests/fixtures/hooks/claude-code/<version>/`, and writes the
field-presence table, the latency numbers and the two fail-open results to
`tests/fixtures/hooks/README.md`.

Prerequisites: `claude` on PATH with a working login (`claude -p "reply ok"` prints an
answer) and network access to `example.com`. With no `codex` installed the table says so and
no Codex row is invented; that gap is backlog T-091b.

`capture.sh` is the manual fallback from the first run (2026-12-01): copy it and a settings
file into a private directory, run one session by hand, and delete the payloads afterwards —
they contain prompts and tool inputs.

Result and conclusion: `docs/plan/log/2026-12-04.md`, section "T-091a", and
`docs/detection-spec.md` §3.6.
