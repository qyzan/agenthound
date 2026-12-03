# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M4 code complete · **Updated:** 2026-12-03 (T-101 landed)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-092 | spike: Tauri PSS + tray on stock GNOME | M | not started — gates T-050/T-054 |
| T-050 | ui: Tauri shell, socket client, single-instance | M | **partial** — no `tauri` dependency; `ipc_client.ts` returns mock data |
| T-102…T-123 | 19 audit defects, cards filed in the backlog | — | not started; M0/M1 first, each card has its Verify |
| — | (idle otherwise) | — | M0–M4 cards verified green except those defects |

## Next

1. Audit triage in ID order: T-102–T-106 (M0/M1), then T-107–T-119.
2. T-092 (spike) — unblocks T-050/T-054; then T-050 with a real Tauri 2 shell.
3. T-012 follow-up: wire `agenthound agents` to the registry.

## Blocked

| ID | Blocker | Since |
|---|---|---|
| T-050 | depends on spike T-092, which has not run | 2026-12-03 |
| T-012 | registry is done, but `agenthound agents` CLI does not exist | 2026-12-03 |

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-101 | core: reject a sealed event with no `prev` | 2026-12-03 |
| T-100 | core: store cap counts the WAL footprint | 2026-12-03 |
| T-015 | inventory: warm/restart scan budget test | 2026-12-03 |
| T-014 | inventory: fake-home fixtures per family + negative home | 2026-12-03 |
| T-044 | alert: golden payloads + redaction scan | 2026-12-03 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095.** T-090, T-091, T-093
  ran. T-092 (PSS/tray), T-094 (inotify volume) and T-095 (YAML DSL vs Rust detectors) did not.
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derive
  macros). Bins: `agenthound` (cli), `agenthoundd` (daemon). Dev toolchain `1.100.1`,
  MSRV 1.85 (`msrv` CI job). `cargo run -p xtask -- check` = the CI gates locally.
- Verify filters are substring matches, so a test name must contain the prefix (`event_`,
  `store_`, `file_`, `hooks_`, `gate_`, …). The alert adapters live in `--test headless`, so
  there is no `sinks_` filter.
- **CI runs `cargo clippy --workspace`, not `--all-targets`**, so test-target lints are
  invisible to CI. 32 such lints exist (detect test files mostly); `idle_budget` and
  `fixtures` fail under `--all-targets`.
- **`mono` has no single unit.** `detect` treats it as nanoseconds
  (`DEDUPE_WINDOW_MONO`, `EPISODE_IDLE_THRESHOLD` = 90e9); `alert` treats it as
  milliseconds (`get_mono`, 4 h digest = 14_400_000). Any wiring must pick one.
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in;
  eviction is FIFO per `class_days` (raw → D3/D4 → D1/D2 → incidents), trimmed by
  `incremental_vacuum`, so the file needs `auto_vacuum=INCREMENTAL`.
- The cheap gate filters events whose pid is not in the lineage cache, i.e. unknown
  processes are dropped before the detector — inverted for a detector of the unknown.
- `IpcServer::handle_request` accepts a request with `token: None`; the token is only
  checked when present.
- Fake homes: `tests/fixtures/homes/<family>/` (6 families, one dir each); the negative
  home is an **empty temp dir** (Git cannot store an empty tree); assertions are path-scoped.
- T-015 measured on the merged corpus: warm max ≈ 10 ms, restart ≈ 33 ms (budgets
  300/400); `orchestrate` used to `tick()` the filtered list after a resume, wiping
  `last_tick` so the next restart re-reported the whole home; fixed in `state.rs`.
- `append` rejects a sealed event with no `prev` (genesis is only ours); `open` resumes.
- Known gaps from the fixtures: `scan_dir` makes an `Install` of every non-dot file even
  with no matching family (2228 entries from `/usr/bin`); `persistence::init_pool` resolves
  its DB from `$HOME`, not the scanned home; fingerprints are `mtime` (1 s) + size + inode,
  so a same-size rewrite inside one second is invisible.
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s. Stack fixed
  by `docs/stack.md`; changing a row needs an ADR.

## Do not

- Do not start a task whose `Dep` is not in **Done**.
- Do not add tasks to this file; `backlog.md` owns the list.
