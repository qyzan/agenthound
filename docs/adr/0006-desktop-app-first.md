# ADR-0006 — The desktop app is the default surface; the daemon stays headless

**Status:** accepted · **Date:** 2026-12-01

## Context

The earlier design put a TUI first and treated a local web dashboard as a v0.3
convenience, with alerting as the primary way findings reach people (ADR-0005). That is
the right delivery model for a server or an MDM fleet, and the wrong one for the actual
user: a developer on a laptop who wants to know whether their agent is leaking, and who
will not read `--help` or hand-edit a TOML file to find out.

A tool that only exists behind a command is a tool that stays uninstalled. The
settings surface is also the product's honesty surface: scopes, sensitivity, per-channel
privacy, and coverage limits are exactly the things a user must be able to see and
change without guessing key names.

## Decision

1. **v0.1 ships a desktop app** — tray icon, first-run wizard, settings window, timeline,
   incident view — as the default way to use agenthound on a personal machine.
2. **The app is an IPC client only.** It talks to `agenthoundd` over the existing unix
   socket with the same methods as the CLI. No HTTP listener, no embedded server, no
   second copy of the detection logic, no privilege of its own.
3. **One typed settings schema is the source of truth.** The app, `agenthound config
   set`, and the config file are three views of it; GUI-only state is a bug.
4. **Headless remains first-class.** `agenthound up --headless` keeps every sensor, the
   detector, alerting, the audit log, and the dead-man switch. The server preset loses
   only the windows.
5. **Shell is Tauri 2 with a locally bundled React/TypeScript UI.** Rust core, system
   webview, strict CSP, no remote assets.
6. **Tray is offered in two modes** — resident (always available, ~90 MB of webview) or
   launch-on-demand (0 MB when closed). Which one is the default is an open decision
   measured after release.
7. **No inbound listener and no remote UI**, so chat buttons become `agenthound://` deep
   links instead of HTTP callbacks.

## Consequences

- The product now has a UI to design, test, and package per OS (StatusNotifier on Linux,
  notarized `.dmg` on macOS). Budget: one extra week in v0.1.
- "No GUI at all" stays a supported deployment, which keeps the security story simple:
  the attack surface of the app is the socket the CLI already had.
- Settings must be schema-driven from day one; retrofitting a schema behind hand-written
  dialogs is how GUI and CLI drift apart.
- The webview is the largest RSS cost in the product, so it is explicitly the part a
  user can disable (ARCHITECTURE §11.7).
- Alerting is unchanged: the app is triage, sinks are delivery. ADR-0005 still governs
  what leaves the machine.

## Alternatives

- **TUI only** — rejected: cheapest to build, and still a terminal application. It
  remains available for SSH and minimal systems.
- **Local web dashboard** (`127.0.0.1`) — rejected as the primary surface: another HTTP
  server to secure, a browser tab users close, and no tray or notification integration.
  The Tauri shell reuses the same React screens over a socket instead.
- **Electron** — rejected: ~150 MB baseline for a security tool, and a second runtime to
  patch.
- **Native toolkit (egui/Slint/GTK)** — viable and lighter, but slower to build the
  settings and timeline surfaces, and it forfeits the web UI skills most contributors
  have. Revisit if the webview budget proves unacceptable.
- **GUI without the CLI** — rejected: servers, CI, and MDM need a binary that runs
  without a display server.
