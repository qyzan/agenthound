# Spike S2 — agent hook payloads (T-091)

The capture is automated now:

    cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/

It runs three live sessions per agent in throwaway directories and never edits the user's own
hook files:

| Agent | How the hook is registered |
|---|---|
| Claude Code | a `--settings` file next to a scratch project (`~/.claude/settings.json` untouched) |
| Codex | inline `-c hooks.<Event>=…` overrides plus `--dangerously-bypass-hook-trust`, so `CODEX_HOME` and `auth.json` are never relocated or copied |

The three sessions are the same for both: a normal hook that writes one file per invocation
and logs start/end ns; a hook that exits 1; a hook path that does not exist. The last two
answer the card's "does the agent block when the hook fails".

It then redacts the payloads (prompts, ids, paths and tool responses become `<…>`; field
names, `tool_name`, `tool_input.url`, `tool_input.command` and `model` stay), writes one
fixture per event and tool under `tests/fixtures/hooks/<agent>/<version>/`, and writes the
field-presence table, latency numbers and fail-open results to `tests/fixtures/hooks/README.md`.

Prerequisites: `claude -p "reply ok"` and `codex login status` both work; Claude's capture
session also needs network access to `example.com` (`WebFetch`), while Codex stays local
(`echo` and `apply_patch` inside its sandbox).

`capture.sh` is the manual fallback from the first run (2026-12-01): copy it and a settings
file into a private directory, run one session by hand, and delete the payloads afterwards —
they contain prompts and tool inputs.

Result and conclusion: `docs/plan/log/2026-12-04.md` ("T-091a", "T-091b") and
`docs/detection-spec.md` §3.6.
