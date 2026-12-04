# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M0–M6 code complete; M6.5 closed except T-132 · **Updated:** 2026-12-04 (T-134/T-135 done; T-132 next)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-132 | daemon: fake home → file sink, end to end (e2e) | M | queued |
| T-133 | detect: the four shipped rules as Rust detectors + TOML (ADR-0008) | L | queued |

## Next

1. T-136 (`net.sample_gap` → `Status.gaps`), T-137 (`posture` in `status.get`), T-138 (remote sinks).
2. T-091 after a `claude /login` (and a Codex install): capture the tool payloads.

## Blocked

- T-091 (hook payloads): the local `claude` 2.1.278 session fails with "OAuth session expired", and
  no `codex` is installed, so no live `PreToolUse` payload can be captured on this machine.

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-135 | config sensor: one `config.change` row per changed leaf | 2026-12-04 |
| T-134 | core: per-kind fields ride inside `Event.extras` (ADR-0009) | 2026-12-04 |
| T-093 | spike: the store holds ≈14.5 k events/s with a p99 of 0.12 ms | 2026-12-04 |
| T-090 | spike: 250 ms sampling attributes 98 % of 200–800 ms connections at 2.7 % CPU | 2026-12-04 |
| T-131 | cli: `agenthound up --headless` runs the daemon loop the unit calls | 2026-12-04 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095** (T-092/094/095 all ran).
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derives); bins `agenthound`/`agenthoundd`; toolchain `1.100.1`, MSRV 1.89; `xtask check` = CI gates locally.
- Verify filters are substring matches, so a test name must carry its prefix (`event_`, `doctor_`, …); alert adapters live in `--test headless`. `xtask check` = CI.
- **`mono` has no single unit.** `detect` uses ns (`EPISODE_IDLE_THRESHOLD` = 90e9); `alert` uses ms (4 h digest = 14_400_000).
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in; a round evicts
  the oldest rows of the cheapest `class_days` class (raw → D3/D4 → D1/D2 → incidents), then trims the freelist;
  a row larger than the whole budget is evicted alone rather than skipped.
- Cap eviction records evicted ids (`evicted_events`, only those a survivor still names), so `verify()` counts a gap as `Replay.trims`; a genuine `PrevMismatch` still reports.
- Gate: unknown pids pass (lineage is attribution only); `Default` filters nothing; `parse_rule` rejects unknown predicates and a non-mapping `match:`; a non-list `any_of`/`one_of`/`all_of` is a `NotASequence` (T-126, empty list still adds no constraint — spec silent); two operators on one field are an `InvalidField` (T-127); `matches` is unanchored regex (ADR-0007, accepted).
- `handle_request` refuses `token: None` (`missing token`) and a wrong token (`invalid token`); nothing is exempt.
- `events.subscribe` answers one coalesced 250 ms batch (`events`, `dropped`); `publish` holds ≤ 8192, drops the oldest.
- Fake homes: `tests/fixtures/homes/<family>/` (6); `agenthound agents` scans `$HOME`/`--home`, sorted, nothing when empty, `version` `-` (T-013).
- `agenthoundd` binds its socket before the sensors and polls it non-blocking each tick; `status.get` reports
  the started sensors, rows enter the 250 ms coalescer, shutdown removes socket + token (`AGENTHOUNDD_SOCKET`).
- Detect stage (T-129): each tick reads rows back, runs `detect::run` over this run's events, and puts one
  envelope per new finding into the spool (`install`/`binary_hash` `-`, version `1`, incident = alert id, rules embedded).
- Sensors: `sensor-net` samples pids every 250 ms (`/proc/net/tcp` + fds, `net.sample_gap`); `sensor-file` reports
  a path once then on a stamp change, ≤ 1 per 200 ms (`.env`/creds `Secret` 30 d, agent config `D1`, else `Raw`); `sensor-process` polls every 1 s, prefers netlink.
- `append` rejects a sealed event with no `prev`; `open` resumes a stored head, or restarts at genesis if the last row has no id (`replay` flags it).
- Unmatched files are `Candidate`s, never `Install`s; `counts.installs` is distinct `(family, scope)`; checkpoints in `<home>/.inventory_scan_checkpoints.db`, fingerprint = one `stat` (mtime+ctime s+ns, size, inode).
- Tray (T-054): red = critical, amber = degraded/pause; badge counts open critical/high; pause 15 m/1 h/4 h
  resumes itself; hidden freezes the webview; tray off = quit (0 MB).
- Memory (T-056): 125.1 open / 80.5 tray / 0 closed vs 150/90/0; hidden freezes the webview at once and the shell sets `WEBKIT_DISABLE_DMABUF_RENDERER=1`.
- Wizard (T-051): step 2 calls `scan.start`; only a finished scan earns "Monitoring now active", and a real run stops in step 2 today.
- Supply chain (T-061): `deny.toml` allows ten licenses, denies wildcards/foreign registries, no advisory ignores; `cargo audit` clean; `scripts/sbom.sh` writes CycloneDX per package.
- Release (T-060): dist targets the host (`--artifacts local`); app bundles, other OSes and cosign are in `release-app.yml`.
- A11y (T-056): `?` sheet, Escape + focus return, named controls, row summaries, no px sizes (zoom-safe).
- Doctor (T-055): static matrix + daemon report; unreported = `unavailable`; one copy-paste fix per gap.
- Timeline/Incident (T-053): rows expand to evidence ids, gaps inline; the incident shows five lines, tier/score/threshold, evidence, reversible remediation. No daemon methods.
- Settings (T-052): one entry per §3 key; effective value + `source` always shown; invalid windows rejected before `settings.set`; delete-all typed; secrets masked.
- Shell (T-050): `status()` is `Live` only when `status.get` answers, else `Degraded { reason }`; token `<socket>.token` `0600`; one shell per session (needs GTK/WebKit headers).
- Watch rate (T-094): npm install 2.9k events/s (6x the 500/s trigger, peak 14.9k/s, 1.2k paths), cargo ~100/s, editor 203/s; debounce folds 67/58/95 % at depth 6 but not the aggregate.
- ADR-0009 landed (T-134): `Event.extras` (`#[serde(flatten)]`) is written through `set_extra`, which refuses the 13
  envelope names; chain and redaction already covered it. `sensor-config` (T-135) polls the three settings files every
  250 ms, first read = baseline, one `config.change` row per changed/added/removed leaf, `file` folded to `~/…`.
- Rule shape (T-095): rules fit as Rust + TOML; 13 of §3.1's constructs used, 9 unused. ADR-0008 accepted; T-133 does the swap.
- Detonation (T-062): shipped rules are `rules/detection/*.yaml` (4 of v0.1), run by `detect::run`
  (event rules + sequence matcher); §9's whole-repo upload and model switch have no scenario yet.
- Audits (2026-12-04): every Verify of T-001–T-044 and the 13 of T-100–T-123 exits 0 with `clippy --all-targets`; probes filed T-125 (64 KiB cap + 40 KiB events → 96 KiB, 1 row, `Ok`) and T-126/T-127 (non-list `any_of:`, second operator accepted).
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s (`docs/stack.md`).

## Do not

- Do not start a task whose `Dep` is not in **Done**; `backlog.md` owns the list, not this file.
