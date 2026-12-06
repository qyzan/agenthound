# State

> Read this file, the newest `log/` entry, and the card you are doing. Nothing else.
> Rewrite this file after every task; keep it under 80 lines.

**Milestone:** M6.12 — fifth audit redo · **Updated:** 2026-12-06 (fifth audit filed: `audit-2026-12-06-kelima.md`; work restarts from T-243 on `plan/audit5-2026-12-06`; `main` = **T-209** (`e325719`); branches `task/T-244-*`…`task/T-258-*`, `task/T-241-measure-pss` are reference only)

## Now

| ID | Task | Size | Status |
|---|---|---|---|
| T-260 | (redo of T-245) the daemon's own credential reads are not reads | M | next |

## Next

1. M6.12 order: N (T-259, T-260, T-261) → O (T-262, T-263, T-264, T-265) → P (T-266, T-267, T-268, T-269) → Q (T-270, T-271) → R (T-272, T-273, T-274, T-275). Each card branches from the previous card's branch.
2. Proof rule (user decision 2026-12-06): the report pastes the Verify `test result` lines verbatim and names the new tests; a code card whose commit touches nothing under `crates/ ui/ rules/ scripts/ tests/ xtask/` is blocked, not done.
3. M6.11 decisions still hold (backlog M6.11 intro); do not reopen them.

## Blocked
- **NEW-15/NEW-16 (P0, still open):** a plain daemon start fires AI-CRED-002 critical; a Codex ChatGPT-login refresh fires AI-REL-002 critical — T-260, T-259.
- **NEW-29:** under `scripts/no-agent.sh` (procfs poll) the session e2e tests are red since T-246; on this host they pass only because the host's `claude` keeps a session warm — T-261.
- **T-204 (partial):** fanotify reader not built (T-275).
- **T-173 (partial):** PSS over budget; superseded by T-274's shipped-bundle number.

## Done (last 4)
| ID | Task | Date |
|---|---|---|
| T-259 | AI-REL-002 as §3.2 says: family login shapes (Claude `sk-ant-oat/ort`, Codex ChatGPT JWT by `iss` + its refresh token) are vendor-shaped; the marks come from the rule TOML; a family-shaped rotation in a warm session is silent; one write is one finding | 2026-12-06 |
| T-243 | the config sensor reduces a credential file's leaf to `origin`/`vendor_shaped` before any row exists, so `events.db`, `timeline.query`, `incident.get` and `export.bundle` carry the key + *changed* only; rows T-210–T-241 wrote are scrubbed once at start and replay as a trim (`scrub_events`) | 2026-12-06 |
| T-242 | detection-spec §1.1.1 gives the two credential files a value-free `config.change` (`keys`, `changed`, `delta[].origin`/`vendor_shaped`, never `old`/`new`/`new_value`); §3.2 defines vendor-shaped and says a family's own in-session rotation is silent and one write is one finding; alerting §6 says no credential value reaches store/timeline/`incident.get`/export and the old rows are scrubbed once as a trim | 2026-12-06 |
| T-246 | `scripts/no-agent.sh` runs a command in a fresh user + PID namespace with `net_admin`/`sys_admin` dropped, exits 2 with the reason instead of falling back; `xtask check` runs `runtime_wake_` and `idle_budget --release` through it, closing T-185/T-188 (idle 0.149 wakeups/s, 0.000 % CPU, 9.6 MB, 0 MB/h; wake 3/3) | 2026-12-06 |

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
- Learn mode (T-221): `LearnEngine` (`detect::baseline`) runs as the daemon's `Learning`; the week starts once per store (`meta.learn_since`) and each family carries its `family@version` signature, so an upgrade resets only that family. `detect_into` observes only the rows no rule cited and withholds a D3/D4 finding only when the destination is in the profile *and* the volume (or, without bytes, the class) agrees — a class match alone hid the D3 exfil family; D1/D2 never. `status.get.learn` = *Learning (day n of 7)*. `cargo test -p ui` has two red `ipc_*` tests, red on `920e3a3` too (date-dependent seed, T-250).
- Detect stage (T-129/T-157): one `Detection` holds the shipped detectors and is fed only the rows each tick appended; its buffer keeps the longest rule window (300 s) by `mono`, and one envelope per new finding is spooled (`install`/`binary_hash` `-`, version `1`, incident = alert id).
- Sensors: `sensor-file` and `sensor-config` watch their *directories* with `notify` (T-158), so a rename-over is seen: a path is reported once then on a stamp change, ≤ 1 per 200 ms (`.env`/creds `Secret` 30 d, agent config `D1`, else `Raw`), and only `Create`/`Modify(Data|Name|Any)`/`Remove` are forwarded — an `Access` read no longer wakes the sensor (T-184); a secret-read watcher (`SensorSecrets`, T-203) reports reads on the credential dirs, never their content, and only stores inside a session; `sensor-net` samples pids every 250 ms (`/proc/net/tcp` + fds, `net.sample_gap`, byte counters from a `NETLINK_SOCK_DIAG` dump, one `Closed` per connection with the last counters read, T-201); `sensor-process` polls every 1 s, prefers netlink; `proc.exec` carries `proc.agent.family` — the registry's `binaries` name it and the whole pid line inherits it (T-200).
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
- ADR-0009 landed (T-134): `Event.extras` (`#[serde(flatten)]`) goes through `set_extra`, which refuses the 13 envelope names; chain and redaction covered it. `sensor-config` (T-135) watches the settings directory (T-158); first read = baseline, one `config.change` row per changed leaf, `file` folded to `~/…`; the two credential files reduce to §1.1.1's `keys`/`changed`/`origin`/`vendor_shaped` row and never carry a value (T-243).
- Hooks (T-091): both deliver `PreToolUse.tool_input` (`url`/`command`; Codex patch text, `model`+`turn_id`, no `prompt_id`), 6.2–9.5 ms, fail open on exit 1 or a missing hook.
- Rule shape (T-095): rules fit as Rust + TOML; 13 of §3.1's constructs used, 9 unused. ADR-0008 accepted; T-133 does the swap.
- Detonation (T-062): the fixture corpus replays through the four detectors (`--test detonation`); §9's upload/model switch have no scenario yet.
- Audits (2026-12-04): every Verify of T-001–T-044 and the 13 of T-100–T-123 exits 0 with `clippy --all-targets`; probes filed T-125 (64 KiB cap + 40 KiB events → 96 KiB, 1 row, `Ok`) and T-126/T-127 (non-list `any_of:`, second operator accepted).
- Budgets: idle < 0.1 % CPU, ≤ 60 MB RSS, ≤ 0.2 wakeups/s, verdict p99 < 2 s (`docs/stack.md`). A host running `claude` is WARM (8–13 wakeups/s, ~1.4 % CPU; T-254 backs it off); measure IDLE under `scripts/no-agent.sh` (T-246) — without `setpriv` the userns grants CAP_NET_ADMIN and the probe picks a blind proc connector. Unix socket paths must stay under 108 bytes.

## Do not

- Do not start a task whose `Dep` is not in **Done**; `backlog.md` owns the list, not this file.
