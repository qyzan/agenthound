# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M4 code complete · **Updated:** 2026-12-03 (T-095 spike landed)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-050 | ui: Tauri shell, socket client, single-instance | M | **partial** — no `tauri` dependency; `ipc_client.ts` returns mock data; T-092 says launch-on-demand (tray is ~140 MB vs 90) |
| T-124 | 1 audit defect, cards filed in the backlog | — | not started; every other M0–M4 card is verified green |

## Next

1. Accept ADR-0008, then replace the YAML rule engine with detectors + TOML.
2. T-124 triage, then T-050/T-054 launch-on-demand (T-092; `docs/desktop.md` §7, ADR-0006 dec. 6).

## Blocked

| ID | Blocker | Since |
|---|---|---|
| T-050 | T-092 measured tray-only at ~140 MB vs the 90 MB budget; the spec still assumes a tray | 2026-12-03 |

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-095 | spike: two rules fit as Rust + TOML; 13 grammar constructs used, 9 unused; ADR-0008 | 2026-12-03 |
| T-094 | spike: inotify 2.9k events/s on `npm install` — installs need class-level coalescing | 2026-12-03 |
| T-092 | spike: shell PSS (open 152 / hidden 150 / tray 151 MB) — tray misses 90 MB | 2026-12-03 |
| T-012 | cli: `agenthound agents` prints the registry (family, path, version, shadow) | 2026-12-03 |
| T-114 | detect: a non-mapping `match:` is an error, not match-all | 2026-12-03 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095** (T-092/094/095 all ran).
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derives); bins
  `agenthound`/`agenthoundd`; toolchain `1.100.1`, MSRV 1.85; `xtask check` = CI gates locally.
- Verify filters are substring matches, so a test name must contain the prefix (`event_`,
  `store_`, `file_`, `hooks_`, …); the alert adapters live in `--test headless` (no `sinks_`).
- CI and `xtask check` lint with `--all-targets`; no `#[allow]` was needed to get there (T-123).
- **`mono` has no single unit.** `detect` uses ns (`EPISODE_IDLE_THRESHOLD` = 90e9, `within`
  parsed to ns at load); `alert` uses ms (`get_mono`, 4 h digest = 14_400_000).
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in; a round
  evicts the oldest rows of the cheapest non-empty `class_days` class (raw → D3/D4 → D1/D2 →
  incidents), then trims the freelist (`auto_vacuum=INCREMENTAL`).
- Cap eviction can drop rows between survivors, so `verify()` reports `PrevMismatch` after a
  trim; nothing polls it yet, and a future tamper reporter must not call that tampering.
- Gate: unknown pids pass (lineage is attribution only); `Default` filters nothing; `parse_rule`
  rejects unknown predicates and a non-mapping `match:`; `matches` is unanchored regex (ADR-0007).
- `IpcServer::handle_request` refuses `token: None` (`missing token`) and a wrong token
  (`invalid token`); no method is exempt — the spec defines no tokenless handshake.
- `events.subscribe` answers one coalesced 250 ms batch (`events`, `dropped`, empty inside the
  window); `publish` holds at most 8192 events, drops the oldest and counts them.
- Fake homes: `tests/fixtures/homes/<family>/` (6 families); negative home = empty temp dir.
  `agenthound agents` scans `$HOME`/`--home`, sorted table, nothing when empty, `version` `-` (T-013).
- `agenthoundd` binds its IPC socket before the delivery loop (readiness; `AGENTHOUNDD_SOCKET`).
- Sensors: `sensor-net` samples pids every 250 ms (`/proc/net/tcp` + fds, flags `net.sample_gap`);
  `sensor-file` reports a path once then on a stamp change, ≤ 1 per 200 ms, classes `.env`/creds as
  `Secret` (30 d), agent config `D1`, else `Raw`; `sensor-process` polls `/proc` every 1 s, prefers
  the netlink connector, rebuilds lineage on exec; `compute_diff` names the deepest changed path.
- `append` rejects a sealed event with no `prev` (genesis is only ours); `open` resumes a
  stored head but silently restarts at genesis if the last row has no id (`replay` flags it).
- Unmatched files are `Candidate`s (`scan_candidates`), never `Install`s; `counts.installs` is
  distinct `(family, scope)` pairs; the checkpoint DB is `<home>/.inventory_scan_checkpoints.db`,
  never `$HOME`; a fingerprint is one `stat` of mtime + ctime (s+ns) + size + inode.
- Shell PSS (T-092, floor 25.9 MB): open 151.8 / hidden 149.9 / tray 150.6 / destroyed 92.1 MB —
  webview ~126 MB → native ~141 open, ~140 tray (budget 90); GNOME tray unmeasured; `scripts/measure-pss.sh`.
- Watch rate (T-094, depth 6): npm install 2.9k events/s sustained (6x the 500/s trigger, peak
  14.9k/s, 1.2k paths), cargo ~100/s, editor 203/s; debounce folds 67/58/95 % but not the aggregate.
- Rule shape (T-095): the two rules fit as Rust + TOML; of §3.1 13 constructs are used, 9 unused,
  and `any_of`, `payload_contains`, `requires_*` are not in the grammar. ADR-0008 (proposed).
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s; stack in
  `docs/stack.md`, changing a row needs an ADR.

## Do not

- Do not start a task whose `Dep` is not in **Done**; `backlog.md` owns the list, not this file.
