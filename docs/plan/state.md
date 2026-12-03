# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M4 code complete · **Updated:** 2026-12-03 (T-103 landed)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-092 | spike: Tauri PSS + tray on stock GNOME | M | not started — gates T-050/T-054 |
| T-050 | ui: Tauri shell, socket client, single-instance | M | **partial** — no `tauri` dependency; `ipc_client.ts` returns mock data |
| T-104…T-124 | 21 audit defects, cards filed in the backlog | — | not started; M0/M1 first, each card has its Verify |
| — | (idle otherwise) | — | M0–M4 cards verified green except those defects |

## Next

1. Audit triage in ID order: T-104–T-106 (M0), then T-107–T-124.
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
| T-103 | core: `events.subscribe` batches; publish is bounded | 2026-12-03 |
| T-102 | core: every IPC request needs the session token | 2026-12-03 |
| T-101 | core: reject a sealed event with no `prev` | 2026-12-03 |
| T-100 | core: store cap counts the WAL footprint | 2026-12-03 |
| T-014 | inventory: fake-home fixtures per family + negative home | 2026-12-03 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095.** T-090, T-091, T-093
  ran. T-092 (PSS/tray), T-094 (inotify volume) and T-095 (YAML DSL vs Rust detectors) did not.
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derives); bins
  `agenthound` (cli), `agenthoundd` (daemon); toolchain `1.100.1`, MSRV 1.85; `cargo run -p
  xtask -- check` = the CI gates locally.
- Verify filters are substring matches, so a test name must contain the prefix (`event_`,
  `store_`, `file_`, `hooks_`, …); the alert adapters live in `--test headless` (no `sinks_`).
- **CI runs `cargo clippy --workspace`, not `--all-targets`**, so 32 test-target lints are
  invisible to CI (`idle_budget` and `fixtures` also fail under `--all-targets`).
- **`mono` has no single unit.** `detect` treats it as ns (`DEDUPE_WINDOW_MONO`,
  `EPISODE_IDLE_THRESHOLD` = 90e9); `alert` as ms (`get_mono`, 4 h digest = 14_400_000).
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in; a
  round evicts the oldest rows of the cheapest non-empty `class_days` class (raw → D3/D4 →
  D1/D2 → incidents), then trims the freelist (`auto_vacuum=INCREMENTAL`).
- Cap eviction can drop rows between survivors, so `verify()` reports `PrevMismatch` after a
  trim; nothing polls it yet, and a future tamper reporter must not call that tampering.
- The cheap gate drops events whose pid is not in the lineage cache — inverted for a
  detector of the unknown.
- `IpcServer::handle_request` refuses `token: None` (`missing token`) and a wrong token
  (`invalid token`); no method is exempt — the spec defines no tokenless handshake.
- `events.subscribe` answers one coalesced 250 ms batch (`events`, `dropped`, empty inside the
  window); `publish` holds at most 8192 events, drops the oldest and counts them.
- Fake homes: `tests/fixtures/homes/<family>/` (6 families, one dir each); the negative
  home is an **empty temp dir** (Git cannot store an empty tree); assertions are path-scoped.
- T-015 measured: warm max ≈ 10 ms, restart ≈ 33 ms (budgets 300/400); `orchestrate` used
  to `tick()` the filtered list after a resume, wiping `last_tick`, so a restart re-reported.
- `append` rejects a sealed event with no `prev` (genesis is only ours); `open` resumes a
  stored head but silently restarts at genesis if the last row has no id (`replay` flags it).
- Known gaps from the fixtures: `scan_dir` installs every non-dot file even with no matching
  family (2228 entries from `/usr/bin`); `init_pool` resolves its DB from `$HOME`, not the
  scanned home; fingerprints are `mtime` (1 s) + size + inode, so a 1 s in-place rewrite hides.
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s. Stack fixed
  by `docs/stack.md`; changing a row needs an ADR.

## Do not

- Do not start a task whose `Dep` is not in **Done**.
- Do not add tasks to this file; `backlog.md` owns the list.
