# Agent inventory

How agenthound answers *"how many agents are on this laptop?"* — and why the answer
is four numbers, not one.

The inventory is not a side feature: it is the registry that lineage recognition,
config guarding, and egress allowlisting all depend on
(see [`../ARCHITECTURE.md`](../ARCHITECTURE.md) §12).

---

## 1. Definition

An **agent** is an LLM-driven loop that:

1. sends context to a model,
2. executes tools or commands locally, and
3. holds a credential.

Surfaces:

| Surface | Blast radius | Examples |
|---|---|---|
| CLI / TUI | full shell, filesystem, network | Claude Code, Codex CLI, Gemini CLI, Aider, OpenCode, Goose, Qwen Code, Crush |
| IDE extension | editor workspace + integrated terminal | Cursor, Windsurf, Cline, Roo Code, Continue, Copilot, Kiro |
| Desktop app | files it is granted, its own connectors | Claude Desktop, ChatGPT Desktop |
| Local runtime | answers prompts; no tools unless wired | Ollama, llama.cpp server, vLLM, text-generation-webui |
| Tool server (MCP) | inherits the calling agent's privileges | stdio/HTTP/SSE MCP servers |
| SDK / framework | whatever the user's script does | OpenAI Agents SDK, LangChain, CrewAI |

Surface is not cosmetic: a local runtime that only answers prompts and a CLI with
`--dangerously-skip-permissions` are both "agents", but only one predicts incidents.

## 2. Standard anatomy → artifacts

Every agent follows the same lifecycle. That is what makes discovery vendor-agnostic.

| Stage | Artifact | Discovery use | Confidence |
|---|---|---|---|
| install | binary on PATH, package-manager entry | presence, version | confirmed |
| bootstrap | config dir/file | presence, config-guard scope | confirmed |
| auth | credential file, env var, keychain item | exposure watch | confirmed |
| loop | child processes, sockets | lineage, egress attribution | confirmed (while running) |
| record | transcript, logs, history | secondary evidence | inferred |

## 3. Discovery channels

| Channel | Method | Cost | Confidence |
|---|---|---|---|
| Binary | PATH walk, `command -v`, `~/.local/bin`, `/usr/local/bin`, brew prefix | low | confirmed (hash + `--version`) |
| Package manager | `npm ls -g --depth=0 --json`, `pipx list --json`, `brew list --json`, `uv tool list` | medium | confirmed |
| Config dir | curated path list (XDG, `~/Library/Application Support`, `%APPDATA%`) | low | confirmed if config file present |
| Process | process table + cmdline patterns | low | confirmed while running |
| Port | known local-runtime ports (11434, 1234, 8000, 5000) | low | candidate → confirmed by probe (opt-in) |
| Editor extension | `~/.vscode/extensions`, `~/.vscode-server/extensions`, JetBrains plugins | medium | confirmed |
| Project marker | `.claude/`, `.cursor/rules`, `AGENTS.md`, `mcp.json`, `.aider.conf.yml` | low | project usage only |

Constraints:

- **Never walk the whole home directory.** Curated roots + the current project.
- Warm scan < 300 ms; cold scan < 2 s. Both measured in CI.
- No network calls during discovery except an explicit, opt-in localhost probe.
- Every path is stat'd, never read, unless it is a known config file (then hashed).

## 4. Signature database

`rules/agents/*.toml`, versioned separately from the binary so new agents ship
without a release.

```toml
version = 3
updated = "2026-11-30"

[family.claude-code]
display          = "Claude Code"
vendor           = "Anthropic"
surfaces         = ["cli"]
binaries         = ["claude"]
process_patterns = ["(^|/)claude$", "node .*@anthropic-ai/claude-code"]
config_dirs      = ["~/.claude"]
config_files     = ["~/.claude/settings.json", "~/.claude.json", "~/.claude/.credentials.json"]
credential_files = ["~/.claude/.credentials.json"]
env_markers      = ["ANTHROPIC_API_KEY", "ANTHROPIC_BASE_URL"]
endpoints        = ["api.anthropic.com"]
auth_kinds       = ["oauth", "api-key"]
version_cmd      = ["claude", "--version"]

[family.codex]
display          = "Codex CLI"
vendor           = "OpenAI"
surfaces         = ["cli"]
binaries         = ["codex"]
config_dirs      = ["~/.codex"]
config_files     = ["~/.codex/config.toml", "~/.codex/auth.json"]
credential_files = ["~/.codex/auth.json"]
env_markers      = ["OPENAI_API_KEY", "OPENAI_BASE_URL", "CODEX_API_KEY"]
endpoints        = ["api.openai.com", "chatgpt.com"]

[family.cursor]
display          = "Cursor"
vendor           = "Anysphere"
surfaces         = ["ide"]
process_patterns = ["(^|/)Cursor$", "cursor-agent"]
config_dirs      = ["~/.cursor", "~/Library/Application Support/Cursor"]
endpoints        = ["api.cursor.sh", "api2.cursor.sh"]

[family.ollama]
display   = "Ollama"
vendor    = "Ollama"
surfaces  = ["runtime"]
binaries  = ["ollama"]
listen    = [{ port = 11434, probe = "/api/tags" }]
endpoints = ["127.0.0.1:11434"]
```

Field contract:

- `binaries` — names resolved on PATH, then hashed.
- `generic_binaries` / `exe_paths` — a `binaries` name too common to mean the agent on its
  own (`agent`) counts as this family only when the process's executable path matches one
  of the `exe_paths` globs (`~` is the home); every other binary matches by name alone.
- `process_patterns` — regex over full cmdline, needed when the process name is just
  `node` or `python`.
- `config_dirs` / `config_files` — presence, and the exact paths config-guard hashes.
- `credential_files` — watched for non-agent readers (rule AI-CRED-002).
- `endpoints` — seeds the per-family egress allowlist. **This list is the definition
  of "known destination".**
- `auth_kinds` — used by the posture score (subscription vs api-key vs local).

Every entry ships with a fixture (a fake home directory) and a negative fixture. A
signature without both fails CI.

### Seeded families (v4, 2026-12-04)

Paths below are the vendor defaults on Linux; each `rules/agents/<family>.toml` also carries
macOS variants, env overrides and endpoints.

| Family | Binary | Default config / credential path | Surface |
|---|---|---|---|
| `claude-code` | `claude` | `~/.claude/settings.json`, `~/.claude/.credentials.json` | cli |
| `codex` | `codex` | `~/.codex/config.toml`, `~/.codex/auth.json` | cli |
| `cursor` | `agent`, `cursor-agent` | `~/.cursor/cli-config.json` (`$XDG_CONFIG_HOME/cursor`), data `~/.local/share/cursor-agent` | cli + ide |
| `gemini-cli` | `gemini` | `~/.gemini/settings.json`, `~/.gemini/oauth_creds.json` | cli |
| `antigravity` | `agy` | `~/.gemini/antigravity-cli/settings.json` | cli + desktop |
| `copilot-cli` | `copilot` | `~/.copilot` (`$COPILOT_HOME`) | cli |
| `opencode` | `opencode` | `~/.config/opencode/opencode.json`, auth `~/.local/share/opencode/auth.json` | cli |
| `crush` | `crush` | `~/.config/crush/crushrc` | cli |
| `goose` | `goose` | `~/.config/goose/config.yaml` | cli |
| `qwen` | `qwen` | `~/.qwen/settings.json` (`$QWEN_HOME`) | cli |
| `cline` | `cline` | `~/.cline/data/settings/` | cli + ide |
| `windsurf` | — | `~/.codeium/windsurf/mcp_config.json` | ide |
| `amp` | `amp` | `~/.config/amp/settings.json` | cli |
| `freebuff` | `freebuff` | `~/.config/manicode/credentials.json` (`$FREEBUFF_CONFIG_DIR`) | cli + desktop |
| `kiro` | `kiro-cli` | `~/.kiro/config.json` | cli + ide |
| `aider` | `aider` | `.aider.conf.yml` (home or repo) | cli |
| `ollama` | `ollama` | port 11434 | runtime |

One path worth calling out: **Freebuff's config directory is `~/.config/manicode`**, not `~/.freebuff` — the CLI's transcripts, run state and `credentials.json` all live there, and the workspace marker `.freebuff/project-id` sits in the project instead.

Two consequences of that table:

- **Gemini Code Assist for individuals was retired** (2026-12): `gemini-cli` still installs and
  still takes an API key, but the individual OAuth sign-in now fails and points at
  Antigravity. A `gemini-cli` install without `oauth_creds.json` is a live binary with no
  credential, which the `credentialed` count reflects.
- **A custom install path is not a signature.** Paths moved by a vendor env var
  (`CURSOR_CONFIG_DIR`, `COPILOT_HOME`, `QWEN_HOME`, `CLINE_DIR`) are listed so a scan can
  still match the default location, but a directory the user picked by hand needs a custom
  entry; that is a UI card (`docs/plan/backlog.md` T-140), not a seeded path.

## 5. Resolution algorithm

Inputs: candidate installs from all channels. Output: a deduped registry.

```
for each candidate:
  resolve symlinks / npm shims to the real entrypoint
  if binary is executable and `version_cmd` succeeds:
      status = installed, confidence = confirmed
  else if package-manager entry exists but binary is gone:
      status = stale,     confidence = confirmed
  else if config dir exists:
      status = remnant,   confidence = inferred
  else if process running with matching cmdline:
      status = runtime-only, confidence = confirmed
  else if port open:
      status = candidate, confidence = inferred

dedupe key = (family, install_scope, realpath)
merge: confirmed > stale > remnant > runtime-only > candidate
```

Attribution of a *process* to a family:

1. cmdline matches a `process_patterns` entry, **or**
2. executable realpath is a known binary, **or**
3. executable is a generic runtime (`node`, `python`) whose cmdline resolves inside a
   known install path.

If none match but the process reads a credential file, it is recorded as
`unknown-agent` — never silently attributed, because a wrong attribution poisons the
correlator.

## 6. Counting semantics

| Metric | Definition | Why it matters |
|---|---|---|
| `families` | distinct families with status ∉ {remnant, candidate} | surface area |
| `installs` | `(family, scope)` pairs | duplicate or stale installs |
| `running` | families with a live process at scan time | current exposure |
| `shell_capable` | surfaces ∩ {cli, ide} with a tool-execution capability | blast radius |
| `credentialed` | has a credential file or env key present | can spend money / push code |
| `mcp_servers` | distinct MCP processes or configured servers | tool surfaces with agent privileges |
| `unapproved` | not in the user's allowlist | shadow AI |

The headline number the UI shows is **`shell_capable ∩ credentialed`** — the count of
agents that can both execute commands and authenticate. That is the number that
predicts incidents; the rest are context.

Sample output:

```
AgentHound inventory — 5 families · 6 installs · 3 running · 2 shell-capable

FAMILY       SURFACE  VERSION  RUNNING  AUTH          ENDPOINT            POSTURE
claude-code  cli      2.1.292  yes      subscription  api.anthropic.com   ok
codex        cli      0.160.1  yes      api-key       api.openai.com      ok
cursor       ide      —        yes      api-key       api.cursor.sh       no-deny-rules
aider        cli      0.86.2   no       api-key       api.openai.com      ok
ollama       runtime  0.6.1    yes      local         127.0.0.1:11434     n/a

MCP servers: 4 (3 stdio, 1 http :3001) — 1 not in allowlist
Project: /home/u/acme — .claude/settings.json has no deny rule for .env
```

## 7. Posture score

Per agent, 0–100 (higher = more dangerous). Shown next to the count so "6 agents" is
not mistaken for "6 problems".

| Check | Weight | Note |
|---|---|---|
| shell access | 20 | CLI/IDE with tool execution |
| auto-approve / YOLO flag observed | 15 | `--dangerously-skip-permissions`, `--full-auto` |
| sandbox disabled | 15 | `danger-full-access`, network in write sandbox |
| no deny rule for `.env` | 10 | checked for the current project |
| credential file mode > 0600 | 10 | world/group readable |
| endpoint not in family set | 25 | hijack indicator — also fires D2 |
| version older than 90 days | 5 | unpatched |
| MCP servers attached | 5 per, max 15 | each is a tool surface |
| key shared across families | 10 | key sprawl |

Bands: 0–20 `ok`, 21–45 `review`, 46–70 `risky`, 71+ `critical`. Weights add up and cap at 100; a check whose input cannot be read
contributes 0, so the band describes observed risk (ADR-0010). The machine-wide figure is the
worst agent's band and score (`"risky 52"`), or `unknown` before the first scan.

## 8. Refresh

| Trigger | Cost |
|---|---|
| first install, `--full` | complete COLD scan (≤ 2 s p95) |
| boot / `agenthound up` | fingerprint check; re-read only changed artifacts (~300 ms) |
| exec of an unknown binary | targeted inspect of one path |
| fs change under a known config root | re-hash that family only |
| resume from suspend | reconciliation scan over fingerprints |
| every 30 min (jittered) | integrity tick: mtime (ns) + ctime + size, no hashing |
| `agenthound inventory --refresh` | forced full scan |

Nothing here runs on a fast timer: between triggers the inventory costs zero. See
[`../ARCHITECTURE.md`](../ARCHITECTURE.md#6-execution-model-scan-once-then-react) §6.

Diffs emit `agent.discovered` / `agent.updated` / `agent.removed`. A new binary that
appears within 30 minutes of egress to a non-vendor domain is the relay signature
(AI-INV-001).

## 9. Limitations

- Portable/zip installs, containers, WSL, and remote SSH sessions are invisible or
  partial. The UI prints **"not scanned"**, never "none".
- A rebranded fork may resolve as `unknown`; that is reported with
  `confidence: inferred` rather than a guessed family.
- Cloud-only agents leave no local artifact.
- Counting is per machine and per user account, never a fleet metric.
- Signature paths drift with vendor versions; fixtures catch it, users do not.
