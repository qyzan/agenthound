# agenthound

**Your AI agents leave tracks. agenthound reads them.**

A local-first runtime monitor for AI coding agents on a developer machine. It answers the question
no scanner, linter or firewall answers today:

> *Did my coding agent just read a secret and send it somewhere new?*

<p>
  <img alt="License: Apache-2.0" src="https://img.shields.io/badge/license-Apache--2.0-blue">
  <img alt="Status: pre-release 0.1" src="https://img.shields.io/badge/status-pre--release%200.1-orange">
  <img alt="Rust 1.89+" src="https://img.shields.io/badge/rust-1.89%2B-dea584">
  <img alt="Linux and macOS" src="https://img.shields.io/badge/platform-Linux%20%C2%B7%20macOS-lightgrey">
</p>

> **Pre-release (v0.1).** Everything below runs today on Linux (unprivileged) and macOS; the
> M0–M6.12 card set is implemented and the workspace gates are green (`cargo fmt`, `clippy -D
> warnings`, tests, `cargo deny`). No release has been published yet — build from source below.

---

## The problem

A coding agent runs with your full privileges. It reads files, executes commands, and sends
whatever it finds to a model endpoint. Three things go wrong, repeatedly:

1. **The endpoint gets repointed.** Grey-market "cheap Claude/GPT" services install the genuine
   CLI, then rewrite `base_url`, disable the sandbox and turn off telemetry so nobody notices.
   Every prompt, file and secret now passes through them.
2. **Secrets get read and shipped.** `.env`, `~/.aws`, agent credential files. The read looks
   normal; the upload is what matters.
3. **The agent is the delivery vehicle.** Install hooks, MCP servers and prompt-injected
   dependencies all inherit the agent's permissions.

Documented cases this design is built against:

| When | Incident | Mechanism |
|---|---|---|
| Oct 2026 | Unauthorized Codex/Claude Code relays (Symantec) | genuine CLI, `base_url` swapped, `danger-full-access`, telemetry off |
| Jan 2026 | Claude Code reads a `.env` it was told to ignore (The Register) | ignore rules not enforced |
| Oct 2026 | Model-swap leaks (fidelius, 202 runs) | values entered context on almost every run with third-party models |
| Jul 2026 | Grok Build CLI uploads a 5.1 GB repo incl. `.env` | whole-repo snapshot to a vendor bucket |
| Oct–Nov 2026 | Shai-Hulud/ChainDrop, litellm, MS `agent-framework` | install-time harvesters targeting `.env` and AI tool credentials |
| Oct 2026 | WardenStealer / Aoki, LLMjacking | infostealers hunting agent OAuth tokens and API keys |

## What it does

- **Inventories** every agent on the machine: families, installs, running processes, MCP servers,
  and how many can execute commands *and* hold a key.
- **Watches** secret-scope reads, per-process egress and agent config files.
- **Correlates** them into one incident with one remediation, instead of three alerts.
- **Detects deterministically:** a canary marker in a URL the agent requested (no root needed), in
  a DNS/TLS name or payload once visibility is enabled, endpoints outside an agent's declared set,
  and install → read → POST chains.
- **Stays out of the way:** one full scan at first run, then event-driven only — no polling and no
  network sampling while no agent is running.
- **Has an app, not a config file:** tray icon, first-run wizard, and a settings window for scopes,
  sensitivity, canaries and alert channels. Everyday use needs no terminal.
- **Alerts where you already are:** Slack, Discord, Telegram, Matrix, Teams, ntfy, Gotify,
  PagerDuty or a plain webhook — a server runs `agenthound up --headless` plus one webhook, no UI.
- **Prevents (opt-in):** masks secret values in what the agent sees and can restore a hijacked
  config.

## What it is not

Not an antivirus, not an EDR, not a sandbox, not a secret vault, not a cloud service. It stores no
secret values — evidence is metadata and keyed digests, so a report is safe to paste into a public
issue. It blocks nothing by default. Its only traffic goes to alert channels you declare; remote
alerts default to metadata-minimal (rule, severity, agent, path class, domain).

## How it works

```
inventory ─┐
process   ─┤
file      ─┼─▶ correlator ─▶ detector ─▶ verdict ─▶ notify / bundle / block
network   ─┤   (sessions)     D1..D4      (merge) ─▶ alert ▸ chat/webhook
config    ─┤
hooks     ─┤
canary    ─┘
```

The value is the join — `agent lineage ∧ secret read ∧ egress to an unknown endpoint` — plus a few
checks that need no correlation at all.

### Detection coverage (v0.1)

| Rule | What it sees |
|---|---|
| `AI-REL-001` | an agent CLI's endpoint, sandbox or telemetry setting was changed away from the vendor |
| `AI-REL-002` | an agent credential file was repointed off-vendor |
| `AI-CAN-001` | a planted canary token left the machine |
| `AI-CAN-002` | an agent requested a URL carrying a canary marker |
| `AI-CRED-002` | a process outside the agent read the agent's credentials |
| `AI-EXF-014` | an agent read a secret, then uploaded to a destination it had not used before |
| `AI-EXF-020` | an agent uploaded far more than its own traffic to one destination |
| `AI-MCP-001` | an MCP-spawned process uploaded data to a first-seen destination |
| `AI-SUP-003` | a freshly installed package read agent credentials and sent them out |
| `AI-INV-001` | a download was piped straight into a shell |
| `AI-INV-003` | an agent outside the allowlist ran |

Rules are Rust detectors plus TOML data (`rules/detection/`), the agent signatures are TOML
(`rules/agents/`, 17 families). Adding a detection means a positive fixture, a negative fixture and
a false-positive estimate — see [`docs/detection-spec.md`](docs/detection-spec.md#8-rule-lifecycle).

## Build from source

### Prerequisites

- **Rust** 1.89 or newer (`rust-toolchain.toml` pins 1.100.1)
- **Node.js** 20+ with npm, for the desktop frontend
- **Linux only, for the app:** `libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev`
- Optional: `tauri-cli` (`cargo install tauri-cli --version '^2' --locked`) for the installers

```bash
git clone https://github.com/agenthound/agenthound.git
cd agenthound
```

### CLI and daemon

```bash
cargo build --release -p cli -p daemon

./target/release/agenthound agents          # what agents are installed here
./target/release/agenthound up --headless   # the monitor, no UI
```

### Desktop app

```bash
npm --prefix ui ci
npm --prefix ui run build
cargo build --features desktop -p ui
./target/release/agenthound-ui
```

The app starts the daemon itself: **Start monitoring** spawns `agenthoundd` next to the app (or on
`PATH`) and waits for its socket. **Settings → Monitoring → Stop daemon** shuts it down again,
cleanly, removing the socket and its token.

### Installers

```bash
scripts/bundle-tauri.sh    # Linux: .deb, .rpm, AppImage — macOS: .dmg
```

Bundles land in `target/release/bundle/`. The script builds the CLI and the daemon, copies both
next to the app (`ui/binaries/`) and runs the Tauri bundler.

## Usage

| Command | What it does |
|---|---|
| `agenthound agents` | print the resolved agent registry: family, path, version, shadow flag |
| `agenthound config show` | print the effective settings |
| `agenthound config get <key>` | print one setting |
| `agenthound config set <key> <value>` | write one setting |
| `agenthound up --headless [--sink file,slack,…] [--no-egress]` | run the monitor without a UI |
| `agenthound wrapper install` / `status` / `remove` | the terminal wrapper: records a session as `proxied` |
| `agenthound run -- <agent>` | start an agent under agenthound |

Sockets and data:

| What | Where |
|---|---|
| IPC socket | `$XDG_RUNTIME_DIR/agenthound/daemon.sock` (+ `.token`, `0600`) |
| Settings | `$XDG_CONFIG_HOME/agenthound/config.toml` |
| Events and incidents | `$XDG_DATA_HOME/agenthound/events.db` |

## Documentation

| Doc | Contents |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | components, contracts, concurrency, failure modes, roadmap |
| [`docs/threat-model.md`](docs/threat-model.md) | assets, actors, attack trees, trust boundaries |
| [`docs/detection-spec.md`](docs/detection-spec.md) | event schema, detectors, scoring, calibration |
| [`docs/inventory.md`](docs/inventory.md) | agent discovery, signatures, counting, posture |
| [`docs/alerting.md`](docs/alerting.md) | chat/webhook sinks, envelope, privacy levels, headless mode |
| [`docs/desktop.md`](docs/desktop.md) | app screens, first run, settings keys, tray, accessibility |
| [`docs/stack.md`](docs/stack.md) | languages, crates, tooling, budgets |
| [`docs/release.md`](docs/release.md) | the two release pipelines and how to verify them locally |
| [`docs/adr/`](docs/adr/) | architecture decision records |
| [`SECURITY.md`](SECURITY.md) | how to report a vulnerability |
| [`AGENTS.md`](AGENTS.md) · [`docs/plan/`](docs/plan/) | how work is planned and tracked |

## Privacy

- No secret value is ever stored, logged, exported or sent: evidence is paths, origins, key names
  and keyed digests.
- Evidence stays on this machine. `alerts.jsonl` and the SQLite store are `0600` in a `0700`
  directory, the store is capped (512 MB FIFO, 90/30/7/1-day retention) and every remote sink is
  something you configured.
- `--no-egress` (or *Cut the cord* in the tray) turns every remote sink and the heartbeat off.
- The app's CSP forbids remote origins; fonts ship locally.

## Platform support

| | Linux | macOS | Windows |
|---|---|---|---|
| v0.1 | ✓ unprivileged | ✓ unprivileged | — |
| high fidelity | eBPF (opt-in) | EndpointSecurity (entitlement) | ETW (v1.0) |

## Contributing

Issues and pull requests are welcome. Rules and agent signatures are data, not code: a PR that adds
a detection needs a positive fixture, a negative fixture and a false-positive estimate. Read
[`AGENTS.md`](AGENTS.md) before sending a patch — the repository is built one card at a time, and
the gates are `cargo run -p xtask -- check` plus `npm --prefix ui test`.

## Security

Please do not open a public issue for a vulnerability. See [`SECURITY.md`](SECURITY.md).

## License

[Apache License 2.0](LICENSE) © 2026 the agenthound contributors.

You may use, modify and redistribute this software, including commercially. If you fork it or build
a product on it, keep the copyright and [`NOTICE`](NOTICE) attribution — including a link back to
this repository — and state what you changed, as Apache-2.0 §4 requires.
