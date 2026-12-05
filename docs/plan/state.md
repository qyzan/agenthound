# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M6.9 + M6.10 — everything open is a card · **Updated:** 2026-12-05 (T-185 done — `idle_budget` measures a realistic home and an empty control in one run; `main` = T-182; order = `freebuff-runbook.md` phases 0–H; board 140/195)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-186 | Outside a session nothing about a stranger is stored: `drain_processes` stores `proc.exit` only for a pid whose exec it stored, and one exec is one `proc.exec` row (the sensor's `Created` and `Exec` for the same pid fold) | S | todo |

## Next

1. Follow `docs/plan/freebuff-runbook.md` phases, not ID order: 0 done (T-198, T-199) → A done (T-184, T-194) → B (T-185 harness ✓, T-186–T-188) → C exfil (T-200–T-208) → D v0.1 rules (T-209–T-216) → E anti-FP (T-191, T-217–T-223) → F lifecycle/settings/UI → G ADRs (T-231–T-234) → H (T-238–T-241).
2. The user's decisions are in backlog.md's M6.10 intro (`main` = T-182, IDLE gating kept with T-186/T-187, unprivileged-first reads, preset = depth/permission profile); do not reopen them.

## Blocked

- **T-159 (partial):** the idle budget is red — CPU 1.348 %, 20.1 wakeups/s, ~470 MB/h against §6.9's 0.1 % / 0.2 /s / 1 MB/h. Cause: the process sensor walks `/proc` every 1 s and stores a `proc.exec` per new pid (271 of 293 rows in 31 s), plus 250 ms net sampling and the 250 ms loop. Needs a card for §6.4's IDLE gating (no session → no process/network sampling). Thresholds were not relaxed. T-091's auth prerequisite and T-091b's Codex install both cleared.
- **T-183 (partial, 2026-12-05):** §6.4's session shipped as written except its `hook.tool_use` opener (the run loop has no hooks sensor): the `binaries` of the shipped `rules/agents/*.toml` matched against `comm` open a session, §6.7's 5 s dwell applies, 90 s of silence closes it, and outside one no non-agent exec is stored or handed to the sampler. `idle_budget`: **9.729 → 1.248 wakeups/s**, CPU **1.796 → 0.150 %** (budget 0.1), RSS 8.9 MB, disk **28.9 MB/h** (budget 1) — still red. Dominant: the run loop's 1 s wait (it polls `try_accept` and the stop flag, so it cannot block) ≈ 1.0/s, plus the process sensor's 5 s unprivileged fallback ≈ 0.2/s; both file/config watchers and the net sensor now sleep on `recv()`. Needs `poll(2)` on the ipc listener with a signal wake and the proc connector (or a slower fallback); the disk term is WAL checkpointing per append batch.
- **T-183b (partial, 2026-12-05):** the loop no longer ticks: it blocks in `poll(2)` on the ipc listener plus a pipe that the three event sensors and the SIGTERM/SIGINT handler ring, and the only timers left are a warm session (250 ms), a spool with entries (1 s) and the next digest window. `idle_budget`: **1.397 → 0.449 wakeups/s** (budget 0.2), CPU **0.150 → 0.050 %** (now green), RSS 8.9 MB, disk **31.8 MB/h** (budget 1). Dominant: the process sensor's 5 s unprivileged procfs poll (0.2/s) plus whatever still appends rows at idle — 31.8 MB/h is ~0.45 rows/s, the same rate as the extra wakeups, so the loop is not the term anymore; a machine with no new pids or files would sit at 0.2/s. Neither is fixable without the privileged proc connector (§6.3). T-184 removed the notify self-wakeup; the release `idle_budget` after it (empty home) reads **0.848 wakeups/s, CPU 0.200 %, 48.8 MB/h** — still red.
- **T-173 (partial):** §6 is green in both themes, but `scripts/measure-pss.sh --profile tauri` **ran and fails** on this host (DISPLAY=:0, KDE Wayland, WebKitGTK 2.52.6): window open **163.6 MB** vs 150 (162.0 on a second run), tray only frozen **120.2 MB** vs 90, closed 0.0 MB ok. It drives the spike harness, not the shipped bundle. T-092 measured 151.8 MB open on the same stack. Budget not relaxed; needs a card for the open-window footprint or a decision on the measurement.

## Done (last 5)

| ID | Task | Date |
|---|---|---|
| T-185 | `idle_budget`: realistic home (`~/.claude/settings.json`, `~/.codex/config.toml`) + empty-home control, busiest threads named; budget still red | 2026-12-05 |
| T-194 | daemon: `alerts.no_egress` / `up --no-egress` gates every remote sink and the heartbeat, live, and `status.get` says so | 2026-12-05 |
| T-199 | docs: ADR-0014 depth and permission profiles (Quiet / Balanced / Strict) + the `detect.preset` table | 2026-12-05 |
| T-184 | sensors: `watch_dir` drops `Access(_)` so the config sensor's own read of `settings.json` no longer re-arms it (NEW-9) | 2026-12-05 |
| T-198 | docs: the agent log rolls over at ~30 KB (`YYYY-MM-DD-2.md`), so a session no longer reads an 80 KB file | 2026-12-05 |

## Facts a resuming agent needs

- **Decisions frozen 2026-12-01; numbers gated by spikes T-090–T-095** (T-092/094/095 all ran).
- `core` package keeps lib name `agenthound_core` (a crate named `core` breaks derives); bins `agenthound`/`agenthoundd`; toolchain `1.100.1`, MSRV 1.89; `xtask check` = CI gates locally.
- Verify filters are substring matches, so a test name must carry its prefix (`event_`, `doctor_`, …); alert adapters live in `--test headless`. `xtask check` = CI.
- **`mono` has no single unit.** `detect` uses ns (`EPISODE_IDLE_THRESHOLD` = 90e9); `alert` uses ms (4 h digest = 14_400_000). The daemon's `mono` is `CLOCK_MONOTONIC` since boot plus an offset above `Store::head_mono()` (T-145), so a restart keeps rising; ties are legal, regressions are not.
- The cap measures `footprint_bytes()` (DB + `-wal` + `-shm`) after folding the WAL in; a round evicts the oldest rows of the cheapest `class_days` class (raw → D3/D4 → D1/D2 → incidents), then trims the freelist; a row larger than the whole budget is evicted alone rather than skipped.
- Cap eviction records evicted ids (`evicted_events`, only those a survivor still names), so `verify()` counts a gap as `Replay.trims`; a genuine `PrevMismatch` still reports.
- Rules (T-133): four Rust detectors in `detect::rules` + `rules/detection/*.toml` (ADR-0008); the YAML parser, matcher and sequence engine are gone; `Tier` lives in `rules`.
- Profiles (T-199): `detect.preset` = ADR-**0014** (`docs/adr/0014-depth-and-permission-profiles.md`), carded as "ADR-0010" — 0010 is the posture ADR, so T-201/T-203/T-204/T-230 saying ADR-0010 for Quiet/Balanced/Strict mean 0014; Balanced is today's sources, thresholds untouched.
- `handle_request` refuses `token: None` (`missing token`) and a wrong token (`invalid token`); nothing is exempt.
- §5 surface (T-146): `handle_request_with(server, request, Some(&dyn Methods))` keeps the token check in `core`; `daemon::api::Api` answers the other thirteen methods over `Store` + `Document` + `inventory`, rebuilt per request. `Request.args` is optional JSON. `settings.reset` deletes only the config document. Triage lives in the store's `triage` table (`Store::acknowledge`/`snooze`/`triage`), not in `ApiState`, so a restart reads it back; `incident.get` answers `snoozed_until` too (T-148). `daemon_request` forwards `args` (T-147), and `settings.set` renders nested values as TOML inline tables, not JSON.
- `events.subscribe` answers one coalesced 250 ms batch (`events`, `dropped`); `publish` holds ≤ 8192, drops the oldest.
- Fake homes: `tests/fixtures/homes/<family>/` (17); `agenthound agents` scans `$HOME`/`--home`, sorted, `version` `-` (T-013).
- Families (T-139/T-141): seventeen signatures in `rules/agents/` (incl. `freebuff` at `~/.config/manicode`); Cursor is cli+ide (`agent`, `~/.cursor/cli-config.json`),
  Antigravity `agy` reads `~/.gemini/antigravity-cli`, and Gemini Code Assist for individuals was retired (2026-12),
  so `gemini-cli` may hold no credential. `scan_cargo_bin` walks only `.cargo/bin`; `agents` also lists fixed system
  dirs, so tests scope to the home (a host with `/usr/bin/cursor` has one extra row).
- `agenthoundd` binds its socket before the sensors and polls it non-blocking each tick; `status.get` reports
  the started sensors, rows enter the 250 ms coalescer, its verdict is `Needs attention` while any incident is open (`api::is_open` over an in-memory set loaded at start, T-177), else §8's `Coverage incomplete`, else clean, shutdown removes socket + token (`AGENTHOUNDD_SOCKET`). `status.get.no_egress` is the cord `alerts.no_egress`/`up --no-egress` set: while it is on, every non-file sink answers `Ok` without posting (T-194).
- Detect stage (T-129/T-157): one `Detection` holds the shipped detectors and is fed only the rows each tick appended; its buffer keeps the longest rule window (300 s) by `mono`, and one envelope per new finding is spooled (`install`/`binary_hash` `-`, version `1`, incident = alert id).
- Sensors: `sensor-file` and `sensor-config` watch their *directories* with `notify` (T-158), so a rename-over is seen: a path is reported once then on a stamp change, ≤ 1 per 200 ms (`.env`/creds `Secret` 30 d, agent config `D1`, else `Raw`), and only `Create`/`Modify(Data|Name|Any)`/`Remove` are forwarded — an `Access` read no longer wakes the sensor (T-184); `sensor-net` samples pids every 250 ms (`/proc/net/tcp` + fds, `net.sample_gap`); `sensor-process` polls every 1 s, prefers netlink.
- `append` rejects a sealed event with no `prev`; `open` resumes a stored head, or restarts at genesis if the last row has no id (`replay` flags it).
- Unmatched files are `Candidate`s, never `Install`s; `counts.installs` is distinct `(family, scope)`; checkpoints in `<home>/.inventory_scan_checkpoints.db`, fingerprint = one `stat` (mtime+ctime s+ns, size, inode).
- Tray (T-054/T-155): red = critical, amber = degraded/pause; badge counts open critical/high by the episode's own `severity` and `open` flag (T-178: a tier is not a severity; the timeline and `incident.get` both send the word, `null` when none was stored); an episode also carries `title`, the folded `subject` and the RFC 3339 `ts`, so the Activity row dates itself in the user's own zone and, without a read → destination pair, names the title and subject (T-179); pause 15 m/1 h/4 h resumes itself; menu ids dispatch through `trayAction` and the icon tone/badge go to the shell via `set_tray_state`; hidden freezes the webview; tray off = quit (0 MB).
- Wizard (T-051): step 2 calls `scan.start`; only a finished scan earns "Monitoring now active", and a real run stops in step 2 today. Doctor (T-055): static matrix + daemon report; unreported = `unavailable`; one copy-paste fix per gap.
- Supply chain (T-061): `deny.toml` allows ten licenses, denies wildcards/foreign registries, no advisory ignores; `cargo audit` clean; `scripts/sbom.sh` writes CycloneDX per package. Release (T-060): dist targets the host (`--artifacts local`); app bundles, other OSes and cosign are in `release-app.yml`.
- A11y + memory (T-056/T-173): `?` sheet, Escape + focus return, named controls, no px in `.tsx` or `.css`, four distinct severity shapes, a11y run per theme (`AH_THEME=dark|light`); hidden freezes the webview (`WEBKIT_DISABLE_DMABUF_RENDERER=1`). PSS re-measured 2026-12-05: 163.6/120.2/0 MB open/tray/closed vs 150/90/0 — over (T-092 had 151.8 open).
- Timeline/Incident (T-053/T-154/T-170/T-171): rows expand to evidence ids, gaps inline as a hatched `role="note"` *Blind period*; `App` opens an incident from *Open incident* or `agenthound://incident/<id>`; Incident is the Calm layout — `what_happened` as title, recorded steps from evidence, a `−`/`+` diff from the evidence metadata's `key`/`old`/`new`, the daemon's `remediation` steps only (empty list = no button), *It was me — mark as reviewed* = ack, *Remind me in an hour* = snooze 60, *Export a safe report*. Home (T-169): verdict hero with the newest incident's `what_happened` and *See what happened*, posture ring (raw `status.posture` still printed), up to three `doctor.report` fixes, agent cards with running state called *not reported* because `agents.list` has none, coverage from `status.gaps`. Settings (T-052/T-172): one entry per §3 key in one card per group, effective value + `source:` on the same line for every key (T-172 test walks all of them), invalid values rejected before `settings.set`, delete-all typed, secrets masked; the allowlist (T-140) offers the 17 families as pickers and still takes a typed custom id. Doctor (T-172): a row per capability with a named state pill, *Sees*/*Cannot see*, `doctor exit N` and a copyable fix; degraded states listed below.
- Shell (T-050/T-143/T-156): `status()` is `Live` only when `status.get` answers, else `Degraded { reason }`; a live window keeps one `events.subscribe` in flight (250 ms after each answer) and a failure freezes the data behind §8's stale banner with its timestamp; a screen takes `revision` as a prop and re-reads in place, never keyed on it (T-176: a remount lost state and typed Settings text; Settings skips a read while a field is dirty, Incident keeps a local ack); token `<socket>.token` `0600`; one shell per session; build with `npm --prefix ui run build` first, then `cargo build -p ui --features desktop` (GTK/WebKit headers, `tray-icon` feature, icon in `ui/icons/`).
- Design (T-166–T-168): every colour/size/radius is in `ui/src/theme/tokens.ts` (`dark`/`light`, `type`, `spacing`, `radius`, `focusRing`); `theme.css` declares them as `--ah-*` on `data-theme` with both blocks top-level (T-175: nested, a block never matched and the window was unstyled; `theme_css` now reads the applied value), `App` sets it from `app.theme` (`system` follows live) and its toggle writes `app.theme`, `Settings::defaults` is dark; Manrope/Inter/JetBrains Mono are local variable woff2 + OFL in `ui/src/assets/fonts/`; `theme_contrast` holds every pair at 4.5:1 (3:1 large) and `theme_css` keeps the stylesheet equal to the tokens; the shell is header + tabs (Home/Activity/Agents/Health/Settings) on `components/primitives.tsx` (`Button`, `Card`, `Pill`, `SeverityTag`), no hex in components; `docs/design.md` is the direction and inventory.
- Posture (T-142): `posture::collect` reads Claude's `settings.json` (`defaultMode`, `.env` deny) + `~/.claude.json`
  `mcpServers`, Codex `approval_policy`/`sandbox_mode`/`default_permissions`/`sandbox_workspace_write.network_access`,
  plus credential mode and shared-key digests; unread stays 0; a resume rebuilds from the full install list.
- ADR-0009 landed (T-134): `Event.extras` (`#[serde(flatten)]`) goes through `set_extra`, which refuses the 13 envelope names; chain and redaction covered it. `sensor-config` (T-135) watches the settings directory (T-158); first read = baseline, one `config.change` row per changed leaf, `file` folded to `~/…`.
- Hooks (T-091): both deliver `PreToolUse.tool_input` (`url`/`command`; Codex patch text, `model`+`turn_id`, no `prompt_id`), 6.2–9.5 ms, fail open on exit 1 or a missing hook.
- Rule shape (T-095): rules fit as Rust + TOML; 13 of §3.1's constructs used, 9 unused. ADR-0008 accepted; T-133 does the swap.
- Detonation (T-062): the fixture corpus replays through the four detectors (`--test detonation`); §9's upload/model switch have no scenario yet.
- Audits (2026-12-04): every Verify of T-001–T-044 and the 13 of T-100–T-123 exits 0 with `clippy --all-targets`; probes filed T-125 (64 KiB cap + 40 KiB events → 96 KiB, 1 row, `Ok`) and T-126/T-127 (non-list `any_of:`, second operator accepted).
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s (`docs/stack.md`). T-185's realistic-home run: 0.548 wakeups/s (empty control 0.499, Δ0.049 — watchers do not poll), CPU 0.100 %, 80.5 MB/h, RSS 9.3 MB — still red on the first three.

## Do not

- Do not start a task whose `Dep` is not in **Done**; `backlog.md` owns the list, not this file.
