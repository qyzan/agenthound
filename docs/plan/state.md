# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M4 code complete · **Updated:** 2026-12-03 (T-054 tray/deep links landed)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-124 | 1 audit defect, cards filed in the backlog | — | not started; every other M0–M4 card is verified green |

## Next

1. Accept ADR-0008, then replace the YAML rule engine with detectors + TOML.
2. T-055 doctor screen, then T-124 triage; T-056 owns the PSS script vs the §7 budget.

## Blocked

| ID | Blocker | Since |
|---|---|---|
| T-056 | T-092: resident tray measures 150.6 MB and even a destroyed webview 92.1 MB vs the 90 MB budget | 2026-12-03 |

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-050 | ui: Tauri 2 shell (`--features desktop`), real `IpcServer` client, ts-rs types, flock guard | 2026-12-03 |
| T-054 | ui: tray model/menu/badge, pause, notifications, hide-vs-freeze, `agenthound://` links | 2026-12-03 |
| T-053 | ui: Timeline (metadata rows, gap markers) and Incident (five lines, evidence, remediation) | 2026-12-03 |
| T-052 | ui: settings window for every §3 key, Protection group, privacy preview | 2026-12-03 |
| T-051 | ui: first-run wizard (consent → `scan.start` → skippable channel → summary) | 2026-12-03 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095** (T-092/094/095 all ran).
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derives); bins
  `agenthound`/`agenthoundd`; toolchain `1.100.1`, MSRV 1.85; `xtask check` = CI gates locally.
- Verify filters are substring matches, so a test name must contain the prefix (`event_`, `store_`,
  `file_`, `hooks_`, `wizard_`, …); alert adapters live in `--test headless`. `xtask check` = CI.
- **`mono` has no single unit.** `detect` uses ns (`EPISODE_IDLE_THRESHOLD` = 90e9); `alert` uses ms (4 h digest = 14_400_000).
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in; a round
  evicts the oldest rows of the cheapest non-empty `class_days` class (raw → D3/D4 → D1/D2 →
  incidents), then trims the freelist (`auto_vacuum=INCREMENTAL`).
- Cap eviction can drop rows between survivors, so `verify()` reports `PrevMismatch` after a trim; nothing polls it yet.
- Gate: unknown pids pass (lineage is attribution only); `Default` filters nothing; `parse_rule` rejects unknown predicates and a non-mapping `match:`; `matches` is unanchored regex (ADR-0007).
- `IpcServer::handle_request` refuses `token: None` (`missing token`) and a wrong token
  (`invalid token`); no method is exempt — the spec defines no tokenless handshake.
- `events.subscribe` answers one coalesced 250 ms batch (`events`, `dropped`); `publish` holds at
  most 8192 events, drops the oldest and counts them.
- Fake homes: `tests/fixtures/homes/<family>/` (6); `agenthound agents` scans `$HOME`/`--home`, sorted, nothing when empty, `version` `-` (T-013).
- `agenthoundd` binds its IPC socket before the delivery loop (readiness; `AGENTHOUNDD_SOCKET`).
- Sensors: `sensor-net` samples pids every 250 ms (`/proc/net/tcp` + fds, `net.sample_gap`);
  `sensor-file` reports a path once then on a stamp change, ≤ 1 per 200 ms (`.env`/creds `Secret`
  30 d, agent config `D1`, else `Raw`); `sensor-process` polls `/proc` every 1 s, prefers netlink.
- `append` rejects a sealed event with no `prev`; `open` resumes a stored head but silently restarts
  at genesis if the last row has no id (`replay` flags it).
- Unmatched files are `Candidate`s (`scan_candidates`), never `Install`s; `counts.installs` is
  distinct `(family, scope)`; checkpoints in `<home>/.inventory_scan_checkpoints.db`, fingerprint =
  one `stat` of mtime + ctime (s+ns) + size + inode.
- Tray (T-054): red for an open critical, amber for a degraded sensor/sink/pause; badge counts open
  critical/high. Pause 15 m/1 h/4 h resumes itself; quit keeps the daemon. Hidden drops its
  subscription and destroys its webview after 15 min; `app.tray` off closes the app (0 MB).
- Memory (T-092): open 151.8 / hidden 149.9 / destroyed 92.1 MB vs §7 budgets 150/90/90 — resident
  and even destroyed miss, so ADR-0006 decision 6's default stays open (T-056, `scripts/measure-pss.sh`).
- Wizard (T-051): step 2 calls `scan.start`; only a finished scan earns "Monitoring now active"
  (cancelled says so) and skipping step 3 saves nothing — a real run stops in step 2 today.
- Timeline/Incident (T-053): metadata rows expand to the read→socket→destination evidence ids, gaps
  inline; the incident shows the five lines, tier/score/threshold, evidence and ordered reversible
  remediation, export without paths unless toggled. No daemon methods yet.
- Settings (T-052): one entry per §3 key; effective value + `source` always shown; invalid windows rejected before `settings.set`; delete-all typed; secrets masked.
- Shell (T-050): `status()` is `Live` only when `status.get` answers, else `Degraded { reason }`; token `<socket>.token` `0600`; one shell per session (needs GTK/WebKit headers).
- Watch rate (T-094): npm install 2.9k events/s (6x the 500/s trigger, peak 14.9k/s, 1.2k paths), cargo ~100/s, editor 203/s; debounce folds 67/58/95 % at depth 6 but not the aggregate.
- Rule shape (T-095): rules fit as Rust + TOML; 13 of §3.1's constructs used, 9 unused. ADR-0008 (proposed).
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s (`docs/stack.md`).

## Do not

- Do not start a task whose `Dep` is not in **Done**; `backlog.md` owns the list, not this file.
