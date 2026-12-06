# State

> The board only: what is happening now, what is next, what a resuming agent needs. History is in
> the git log; rewrite this file so it stays under ~60 lines.

**Milestone:** v0.1.0 release candidate — every card through T-290 is implemented, gates green ·
**Updated:** 2026-12-06

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| — | Publish v0.1.0: fast-forward `main`, tag, let `release.yml` and `release-app.yml` build | — | next |

## Next

1. After the release: T-278 (WARM-quiet cost), T-279 (short connections under the poll), T-280
   (first-seen per IP), T-281 (tray memory), T-275 (fanotify, deferred by the user).
2. The gates: `cargo run -p xtask -- check`, `cargo clippy -p ui --features desktop --all-targets
   -- -D warnings`, `npm --prefix ui test`.

## Blocked

- T-275 is deferred by the user (the default install is unprivileged), not blocked.

## Recent

| ID | Task |
|---|---|
| T-290 | every saved setting confirms itself; a theme change applies at once |
| T-289 | a Health check opens as a label/value table |
| T-288 | Health list aligned; Settings uses the window's width |
| T-287 | Settings grouped into sections; background services named on Agents |
| T-285 | compact shell: sidebar, drag strip, own window buttons |
| T-283 | readable screens, full-width layout, calm Home |

## Facts a resuming agent needs

- Workspace: `core` (lib `agenthound_core`), `inventory`, `sensors`, `detect`, `alert`, `actions`,
  `daemon`, `cli`, `ui`; bins `agenthound` / `agenthoundd`; toolchain 1.100.1, MSRV 1.89.
  `xtask check` runs the CI gates locally; test filters are substring matches, so a test name
  carries its prefix (`event_`, `doctor_`, …).
- Socket `$XDG_RUNTIME_DIR/agenthound/daemon.sock` + `.token` (`0600`); every IPC request carries
  the token, `handle_request` refuses `None` and a wrong one. `daemon.stop` shuts the loop down and
  removes both, like SIGTERM.
- UI: `npm --prefix ui run build` first, then `cargo build -p ui --features desktop`. Every colour
  and size is a token in `ui/src/theme/tokens.ts` (`--ah-*`); every visible string is in
  `ui/src/i18n/{en,id}.ts` and `app.locale` swaps them live.
- Detection: four Rust detectors plus `rules/detection/*.toml` (ADR-0008), 17 agent signatures in
  `rules/agents/`; profiles are ADR-0014 (`detect.preset`); learn mode profiles each family for 7
  days and never suppresses D1/D2.
- Store: the cap counts `events.db` + `-wal` + `-shm`; evictions are recorded in `evicted_events`,
  so `verify()` calls a trim a trim. Data dir `0700`, files `0600`.
- Sensors: file and config watches are directory watches on create/modify/remove/rename, 200 ms
  debounce; the net sensor samples session pids only; `proc.exec` carries `proc.agent.family`.
- Budgets (`docs/stack.md`, ADR-0013): idle < 0.1 % CPU and ≤ 0.2 wakeups/s; WARM but quiet ≤ 2
  wakeups/s and < 1 %; the window budget is the shipped bundle's measured PSS + 10 %.

## Do not

- Do not start a card whose `Dep` is not done; `backlog.md` owns the list.
