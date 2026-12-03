# agenthound

**Your AI agents leave tracks. agenthound reads them.**

A local-first runtime monitor for AI coding agents on a developer laptop. It answers
one question that no scanner, linter, or firewall answers today:

> *Did my coding agent just read a secret and send it somewhere new?*

Status: **pre-release (v0.1)** — the M0–M4 card set is implemented and the workspace
gates are green (`cargo fmt`, `clippy -D warnings`, tests, `cargo deny`); the release
workflows build the archives and app bundles, but no release has been published yet.
Start with [`ARCHITECTURE.md`](ARCHITECTURE.md). Security reports: [`SECURITY.md`](SECURITY.md).

---

## The problem

A coding agent runs with your full privileges. It reads files, executes commands, and
sends whatever it finds to a model endpoint. Three things go wrong, repeatedly:

1. **The endpoint gets repointed.** Grey-market "cheap Claude/GPT" services install
   the genuine CLI, then rewrite `base_url`, disable the sandbox, and turn off
   telemetry so nobody notices. Every prompt, file, and secret now passes through
   them.
2. **Secrets get read and shipped.** `.env`, `~/.aws`, agent credential files. The
   read looks normal; the upload is what matters.
3. **The agent is the delivery vehicle.** Install hooks, MCP servers, and
   prompt-injected dependencies all inherit the agent's permissions.

Documented cases this design is built against:

| Date | Incident | Mechanism |
|---|---|---|
| Oct 2026 | Unauthorized Codex/Claude Code relays (Symantec) | genuine CLI, `base_url` swapped, `danger-full-access`, telemetry off |
| Jan 2026 | Claude Code reads a `.env` it was told to ignore (The Register) | ignore rules not enforced |
| Oct 2026 | Model-swap leaks (fidelius, 202 runs) | values entered context on almost every run with third-party models |
| Jul 2026 | Grok Build CLI uploads 5.1 GB repo incl. `.env` | whole-repo snapshot to a vendor bucket |
| Oct–Nov 2026 | Shai-Hulud/ChainDrop, litellm, MS `agent-framework` | install-time harvesters targeting `.env` and AI tool credentials |
| Oct 2026 | WardenStealer / Aoki, LLMjacking | infostealers hunting agent OAuth tokens and API keys |

## What it does

- **Inventories** every agent on the machine: families, installs, running
  processes, MCP servers, and how many of them can execute commands *and* hold a key.
- **Watches** secret-scope reads, per-process egress, and agent config files.
- **Correlates** them into one incident with one remediation, instead of three alerts.
- **Detects deterministically** where it can: a canary marker in a URL the agent asked
  for (no root needed), in a DNS/TLS name or payload once visibility is enabled, and
  endpoints outside an agent's declared set, plus install→read→POST chains.
- **Stays out of the way:** one full scan at first run, then event-driven only —
  no polling and no network sampling while no agent is running (<0.1% CPU idle).
- **Has an app, not a config file:** a tray icon, a first-run wizard that scans and
  explains what it found, and a settings window for scopes, sensitivity, canaries, and
  alert channels. Nothing about everyday use requires the terminal.
- **Alerts where you already are:** Slack, Discord, Telegram, Matrix, Teams, ntfy,
  Gotify, PagerDuty, or a plain webhook. A server runs `agenthound up --headless` plus
  one webhook — no UI at all.
- **Prevents** (opt-in): masks secret values in what the agent sees, and can restore
  a hijacked config.

## What it is not

Not an antivirus, not an EDR, not a sandbox, not a secret vault, not a cloud
service. It stores no secret values — evidence is metadata and keyed digests, so a
report is safe to paste into a public issue. It does not block anything by default.
The only traffic it generates is to alert channels you declare yourself; remote
alerts default to metadata-minimal (rule, severity, agent, path class, domain).

## Design in one diagram

```
inventory ─┐
process   ─┤
file      ─┼─▶ correlator ─▶ detector ─▶ verdict ─▶ notify / bundle / block
network   ─┤   (sessions)     D1..D4      (merge) ─▶ alert ▸ chat/webhook
config    ─┤
hooks     ─┤
canary    ─┘
```

The value is the join — `agent lineage ∧ secret read ∧ egress to an unknown
endpoint` — plus a few checks that need no correlation at all.

## Documentation

| Doc | Contents |
|---|---|
| [`ARCHITECTURE.md`](ARCHITECTURE.md) | components, contracts, concurrency, failure modes, roadmap |
| [`docs/threat-model.md`](docs/threat-model.md) | assets, actors, attack trees, trust boundaries |
| [`docs/detection-spec.md`](docs/detection-spec.md) | event schema, rule DSL, scoring, calibration |
| [`docs/inventory.md`](docs/inventory.md) | agent discovery, signatures, counting, posture |
| [`docs/alerting.md`](docs/alerting.md) | chat/webhook sinks, alert payload, privacy levels, headless mode |
| [`docs/desktop.md`](docs/desktop.md) | app screens, first run, settings schema, tray, accessibility |
| [`docs/stack.md`](docs/stack.md) | languages, crates, tooling, memory rationale |
| [`AGENTS.md`](AGENTS.md) + [`docs/plan/`](docs/plan/) | how agents work: contract, board, backlog, per-day log |
| [`docs/adr/`](docs/adr/) | architecture decision records |

## Platform support (target)

| | Linux | macOS | Windows |
|---|---|---|---|
| v0.1 | ✓ unprivileged | ✓ unprivileged | — |
| high fidelity | eBPF (opt-in) | EndpointSecurity (entitlement) | ETW (v1.0) |

## Contributing

Rules and agent signatures are data, not code: a PR that adds a detection needs a
positive fixture, a negative fixture, and a false-positive estimate. See
[`docs/detection-spec.md`](docs/detection-spec.md#8-rule-lifecycle).

## License

Apache-2.0 — see [`LICENSE`](LICENSE).
