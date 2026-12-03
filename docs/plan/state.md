# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M4 code complete · **Updated:** 2026-12-03 (audit/reconciliation)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-092 | spike: Tauri PSS + tray on stock GNOME | M | not started — gates T-050/T-054 |
| T-014 | inventory: fake-home fixtures + negative home | M | **partial** — `report.rs` was built instead; `--test fake_homes` does not exist |
| T-015 | inventory: warm/restart budget test | S | ready, but needs T-014 fixtures |
| T-050 | ui: Tauri shell, socket client, single-instance | M | **partial** — no `tauri` dependency; `ipc_client.ts` returns mock data; its verify command now runs |
| — | (idle otherwise) | — | M0/M3/M4 cards verified green on 2026-12-03 |

## Next

1. T-092 (spike) — unblocks T-050/T-054.
2. T-014 then T-015.
3. T-050 with a real Tauri 2 shell.

## Blocked

| ID | Blocker | Since |
|---|---|---|
| T-050 | depends on spike T-092, which has not run | 2026-12-03 |
| T-012 | registry is done, but `agenthound agents` CLI does not exist | 2026-12-03 |

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-044 | alert: golden payloads + redaction scan | 2026-12-03 |
| T-043 | alert: headless mode + units | 2026-12-03 |
| T-042 | alert: bounded spool, retry ladder, dead-man | 2026-12-03 |
| T-041 | alert: webhook/slack/telegram + HMAC | 2026-12-03 |
| T-040 | alert: envelope, five lines, file sink | 2026-12-03 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095.** T-090, T-091, T-093
  ran. T-092 (PSS/tray), T-094 (inotify volume) and T-095 (YAML DSL vs Rust detectors) did not.
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derive
  macros). Bins: `agenthound` (cli), `agenthoundd` (daemon). Dev toolchain `1.100.1`,
  MSRV 1.85 (`msrv` CI job). `cargo run -p xtask -- check` = the CI gates locally.
- Verify filters are substring matches, so a test name must contain the prefix:
  `event_`, `settings_`, `store_`, `ipc_`, `signature_`, `scan_`, `registry_`, `cold_`,
  `file_`, `process_`, `net_`, `config_`, `canary_`, `hooks_`, `package_`, `sequence_`,
  `gate_`, `baseline_`, `envelope_`, `delivery_`, `ipc_`. Name a test `sinks_*` and
  `cargo test -p alert sinks_` runs it; today the adapters live in `--test headless`.
- **CI runs `cargo clippy --workspace`, not `--all-targets`**, so test-target lints are
  invisible to CI. 32 such lints exist (detect test files mostly); `idle_budget` and
  `fixtures` fail under `--all-targets`.
- **`mono` has no single unit.** `detect` treats it as nanoseconds
  (`DEDUPE_WINDOW_MONO`, `EPISODE_IDLE_THRESHOLD` = 90e9); `alert` treats it as
  milliseconds (`get_mono`, 4 h digest = 14_400_000). Any wiring must pick one.
- Store cap is measured on the main DB file only; in WAL mode that file does not grow
  until checkpoint, so the 512 MB FIFO cap can be exceeded by the `-wal` file.
- The cheap gate filters events whose pid is not in the lineage cache, i.e. unknown
  processes are dropped before the detector — inverted for a detector of the unknown.
- `IpcServer::handle_request` accepts a request with `token: None`; the token is only
  checked when present.
- T-027's `idle_budget` test spawns the daemon, never waits, and asserts `0.0 MB < 60 MB`
  when the process has already exited: it currently proves nothing.
- No git repository: `/home/eric/Riset` has no `.git`, and `crates/`, `tests/`, `aghand/`
  at the parent level are stale duplicates outside the workspace.
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, event→verdict p99 < 2 s.
- Stack fixed by `docs/stack.md`; changing a row needs an ADR.

## Do not

- Do not start a task whose `Depends` is not in **Done**.
- Do not add tasks to this file; `backlog.md` owns the list.
