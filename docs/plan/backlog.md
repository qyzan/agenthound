# Backlog

One card = one agent turn (rarely two). Fields: **S** size (`S` < 30 min, `M` a turn,
`L` two turns — split before starting), **Dep** tasks that must be done, **Read** the only
files to open, **Verify** the one command that proves the card.

A card without `Verify` is not ready. If `Verify` needs a sixth file, the card is too
big: split it in the log instead of reading more.

Status lives in [`state.md`](state.md); this file is edited on planning only.

**Updated:** 2026-12-05 — the re-audit after T-150–T-174 filed T-175–T-183 (M6.8): the default dark theme never applies, every event batch remounts the open screen, the verdict ignores open incidents, the UI guesses severity from tier, and two sensors still wake 10×/s. Before that, M8 filed T-166–T-174: the desktop redesign in the Calm direction,
dark theme first, chosen on the design canvas. Earlier the same day, a repo audit filed T-150–T-164 (M6.7): one alert per rule per
daemon lifetime, AI-REL-001 missing nested keys and firing on removals, `minimal` alerts carrying
paths, the Incident screen and tray unreachable, and the idle budget exceeded. Earlier,
2026-12-04 — the re-audit of T-100–T-123 found three more defects: T-125 (cap
eviction makes no progress) and T-126–T-127 (a non-list `any_of:` and a second operator are
dropped, widening the clause). Earlier: T-100–T-123 filed 2026-12-03; T-124 files the T-100
review finding (a cap trim reads as a chain break). Planning 2026-12-04: T-124–T-127 are done,
so T-128–T-132 are filed for the runtime wiring (M6.5) — the unit calls `agenthound up`, which
the CLI does not have, and the daemon runs no sensor, detector or accept loop. ADR-0008 was
accepted 2026-12-04, so T-133 files the engine swap it commits to. ADR-0009 was accepted later the
same day (option 1), so T-134/T-135 implement it and T-136–T-138 file the runtime gaps that
T-130–T-132 exposed (remote sinks, `posture`, gap markers). T-142 is filed 2026-12-04, after T-137
landed, because §7's config-side inputs still have no collector: every real scan scores 0. IDs are
assigned in one batch and stay fixed.

---

## M0 — foundation

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-001 | S | — | Cargo workspace (`crates/{core,inventory,sensors,detect,alert,actions,daemon,cli}`), `rust-toolchain.toml`, `xtask`, CI running fmt + clippy + test | ARCHITECTURE §17, `docs/stack.md` | `cargo fmt --check && cargo clippy --workspace -- -D warnings && cargo test --workspace` ✅ |
| T-002 | M | T-001 | `core`: event envelope structs, serde, `id`/`prev` hash chain, monotonic ordering, JSONL encode + replay | detection-spec §1 | `cargo test -p core event_` ✅ |
| T-003 | M | T-001 | `core`: settings schema (serde + `schemars`), TOML load/validate, JSON Schema export, `agenthound config get/set/show` | ARCHITECTURE §11.4, `docs/desktop.md` §3 | `cargo test -p core settings_ && cargo run -p cli -- config show` ✅ |
| T-004 | M | T-002 | `core`: SQLite WAL store, single writer thread, retention classes, 512 MB FIFO, redaction assertion, `log.tamper` | ARCHITECTURE §8, detection-spec §1.2 | `cargo test -p core store_` ✅ |
| T-005 | M | T-003 | `core`: unix socket `0600`, `SO_PEERCRED` uid check, session token, `status.get`, `events.subscribe` with 250 ms coalescing | ARCHITECTURE §4/§11.1/§15, `docs/desktop.md` §5 | `cargo test -p core ipc_` ✅ |
| T-006 | S | T-002 | Fixture harness: loads `tests/fixtures/rules/*`, validates schema, honours `skip_in`, `must_not_emit`, `negative_for`; rule execution wired in T-033 | detection-spec §8, `tests/fixtures/rules/AI-CAN-001/` | `cargo test -p detect --test fixtures_schema` ✅ |
| T-100 | M | T-004 | Store cap counts the real footprint — main DB plus `-wal`/`-shm` — so an unchecked WAL cannot exceed the 512 MB FIFO (audit: a 64 KiB cap held on a 2.8 MB footprint because the main file was 4096 B) | ARCHITECTURE §8 | `cargo test -p core store_` | ✅ |
| T-101 | S | T-002 | Chain head only from a sealed event: one carrying `prev: None` that is already sealed must be rejected, not adopted as head | detection-spec §1.2 | `cargo test -p core store_` | ✅ |
| T-102 | S | T-005 | IPC rejects any request with `token: None`; the `SO_PEERCRED` uid check is a precondition, not authentication (audit: the token is only checked when present) | ARCHITECTURE §4/§11.1 | `cargo test -p core ipc_` | ✅ |
| T-103 | M | T-005 | `events.subscribe` streams coalesced events instead of answering an empty `{"subscribed":true}`; `publish` uses a bounded buffer with a drop counter | ARCHITECTURE §4/§15, `docs/desktop.md` §5 | `cargo test -p core ipc_` | ✅ |
| T-123 | S | T-001 | Clean the 32 test-target clippy lints, then add `--all-targets` to `xtask check`/CI — clean first, flag second | `crates/*/tests/`, the CI workflow | `cargo clippy --workspace --all-targets -- -D warnings` | ✅ |
| T-124 | M | T-100 | Cap eviction must not read as tampering: evicting a whole class leaves gaps *between* survivors, so `verify()` reports `PrevMismatch` after a trim. Record what eviction removed (ids, or a per-class watermark) so replay calls that a trim, and a future `record_tamper` caller never files it as a break — a genuine `PrevMismatch` must still be reported | ARCHITECTURE §8, detection-spec §1; `crates/core/src/store/mod.rs`, `crates/core/src/event/jsonl.rs` | `cargo test -p core store_evict_` | ✅ |
| T-125 | S | T-100 | Cap eviction must make progress when the oldest row alone exceeds the remaining budget: with a 64 KiB cap and 40 KiB events, every append ended at a 96 KiB footprint with one row and still returned `Ok`, because a row whose cumulative size passes the budget is never deleted | ARCHITECTURE §8 | `cargo test -p core store_` | ✅ |

## M0.5 — spikes (before the cards they gate)

A spike is time-boxed and throwaway: its output is a number or a captured payload, not
ship code. T-090 ran from `spikes/egress/` (C sampler + Python harness) because no
workspace existed yet; once T-001 lands, later spikes hang off `xtask` instead. Each one gates the cards in **Gates**; a spike whose kill criterion is hit
requires an ADR edit plus the listed spec section in the same turn, never a silent
adjustment. Run T-001 alongside T-090/T-093 — the workspace does not depend on them.

| ID | S | Gates | Question | Kill criterion → consequence | Read | Verify |
|---|---|---|---|---|---|---|
| T-090 | L | T-022, T-035 | Unprivileged, can `socket → pid → lineage` attribute **short** HTTPS connections (200–800 ms, the shape agents actually make) from an agent's process tree at 2 s sampling for ≥ 90 % of requests — and at what CPU/wakeup cost? | < 90 % coverage, or a live session > 2 % CPU / > 150 MB → the polling attribution claim goes: AI-EXF-014 becomes D1/proxy-only, and detection-spec §5 + ARCHITECTURE §6.4 are rewritten | ARCHITECTURE §6.4, detection-spec §5 | `cargo run -p xtask -- spike egress --requests 50` prints per-profile coverage, CPU and wakeups, exits nonzero below 90 % | ✅ |
| T-091a | M | T-025, T-034 | What do Claude Code hooks actually emit: event names, tool-input fields, whether a URL/host/cmd is present, added latency, and what happens when the hook is missing, slow or failing? | No URL or host in any event, > 500 ms added latency, or the agent blocks when the hook fails → AI-CAN-002 becomes proxy-only and `urls[]` is demoted to best-effort in detection-spec §1/§3.6 | detection-spec §3.6, `docs/desktop.md` §3.4 | `cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/` writes redacted real payloads plus a field-presence table per agent version | ✅ |
| T-091b | S | T-091a | The same field-presence row for Codex (`Bash`, `apply_patch`, MCP tools) from a live session instead of the vendor docs | A hosted tool such as `WebSearch` turns out to be visible → the coverage claim widens; otherwise the docs-only note stands | detection-spec §3.6 | `cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/` prints a `codex` row with a version instead of `not installed` | ✅ |
| T-092 | M | T-050, T-054 | Measured **PSS** (not RSS) for window open / hidden / tray-only / webview-destroyed on the target distro, and does the tray icon appear on stock GNOME without an extension? | > 150 MB open, > 90 MB tray, or an invisible tray on stock GNOME → launch-on-demand only, or a different webview shell; ADR-0006 decision 6 and `docs/desktop.md` §7 change | `docs/desktop.md` §7, ARCHITECTURE §11.7 | `scripts/measure-pss.sh --profile tauri` prints four rows against budget, nonzero when out | ✅ |
| T-093 | M | T-004 | Sustained insert rate and p99 latency for a single writer + WAL + per-row `prev` hash chain, at 1k/5k/20k events/s bursts on the dev laptop? | < 2k events/s sustained, or p99 > 50 ms at the peak now promised → the §7 event-rate claim is revised; batch writes or hash per batch (still tamper-evident) before T-004 merges | ARCHITECTURE §7, ARCHITECTURE §6.9 | `cargo test -p core --test store_bench -- --ignored --nocapture` prints the table and asserts the threshold | ✅ |
| T-094 | M | T-020 | Event rate reaching watches on agent config dirs and project secret files during `npm install`, `cargo build` and editor saves; does the 200 ms debounce hold, and does write→rename keep the path attributable? | > 500 events/s sustained, > 20k burst, or rename loses attribution → per-class debounce/sampling or directory-mtime widening; T-020 and ARCHITECTURE §6.3 change | ARCHITECTURE §6.3, detection-spec §1 | `cargo run -p xtask -- spike inotify --workload npm,cargo,editor` prints an events/s histogram per workload | ✅ |
| T-095 | L | T-030, T-031, T-033 | Implement AI-EXF-014 and AI-CAN-001 as plain Rust detectors over TOML thresholds: did the YAML DSL (§3.1–§3.4) express anything that a detector trait + data table could not? | Nothing needed beyond detector code → an ADR supersedes §3.1–§3.4 with "detectors + data"; something did → keep only the constructs actually used and delete the rest | detection-spec §3.1–§3.4, §3.7 | `cargo test -p detect --test rule_shape` green for both rules, plus a log table naming which §3 constructs were used | ✅ |

## M1 — inventory

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-010 | M | T-003 | Signature loader: TOML schema validation, `endpoints`, `credential_files`, `config_dirs`; six families seeded | `docs/inventory.md` §2–3 | `cargo test -p inventory signature_` ✅ |
| T-011 | M | T-010 | Install scanners: PATH, npm global, brew, pipx, cargo bin, editor extensions; fingerprint (`mtime`, size, inode) | `docs/inventory.md` §4 | `cargo test -p inventory scan_` ✅ |
| T-012 | M | T-011 | Registry: resolve + dedupe, counting semantics, shadow-agent flag, `agenthound agents` output | `docs/inventory.md` §5–6 | `cargo run -p cli -- agents` on a fake home | ✅ |
| T-013 | M | T-012 | COLD scan state machine + progress events + fingerprint fast path (restart ≈ 300 ms) + `--full` | ARCHITECTURE §6.2, `docs/inventory.md` §8 | `cargo test -p inventory cold_` ✅ |
| T-014 | M | T-013 | Fixtures: one fake home per family + a negative home; zero installs on the negative | detection-spec §8, `tests/fixtures/` | `cargo test -p inventory --test fake_homes` | ✅ |
| T-015 | S | T-013 | Budget test: warm scan < 300 ms, restart < 400 ms on the fake corpus | ARCHITECTURE §6.9 | `cargo test -p inventory --test budget -- --nocapture` | ✅ |
| T-104 | S | T-011 | `scan_dir` must not turn every non-dot file into a family-less `Install`; registry `counts.installs` counts resolved installs (audit: a 9-artifact corpus reported 2228) | `docs/inventory.md` §5 | `cargo test -p inventory --test fake_homes` | ✅ |
| T-105 | S | T-013 | The checkpoint DB resolves from the **scanned home** (`<home>/.inventory_scan_checkpoints.db`), not the process `$HOME`; the budget test then drops its HOME override | `docs/inventory.md` §8 | `cargo test -p inventory --test budget -- --nocapture` | ✅
| T-106 | S | T-013 | Fingerprint uses nanosecond `mtime` plus ctime, so a same-size rewrite inside one second is detected (audit: the current 1 s granularity is blind to it) | `docs/inventory.md` §4 | `cargo test -p inventory --test budget -- --nocapture` | ✅ |

## M2 — sensors

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-020 | M | T-005 | `sensor-file`: directory watches, 200 ms debounce, secret-class classification from inventory | ARCHITECTURE §6.3 | `cargo test -p sensors file_` ✅ |
| T-021 | M | T-005 | `sensor-process`: procfs polling + netlink connector, exec/exit, lineage cache invalidated on exec | ARCHITECTURE §6.4 | `cargo test -p sensors process_` ✅ |
| T-022 | M | T-021, T-090 | `sensor-net`: socket inode → pid map, 250 ms sampling over the **session's pid set** only (lineage from `sensor-process`, no per-tick `/proc` walk), `ip:port` only; `sni` stays `null`; emits `net.sample_gap` when a tick overruns | detection-spec §2 (sampling coverage), ARCHITECTURE §6.4 | `cargo test -p sensors net_` ✅ |
| T-023 | M | T-020 | `sensor-config`: hash + semantic diff of agent config, emits `config.change` deltas | ARCHITECTURE §3.1 | `cargo test -p sensors config_` ✅ |
| T-024 | M | T-020 | `sensor-canary`: registry, `canary.touch`, marker matching only where visibility allows; refuses name matching in polling profile | detection-spec §3.5 | `cargo test -p sensors canary_` ✅ |
| T-025 | M | T-021 | Hook integrations: Claude Code + Codex, `hook.tool_use` with URL extraction (structured `tool_input.url`, plus command-text extraction), hook health (`hook.health`: age of last event, `hook.unavailable` state — a dead hook is no detection, not a clean bill), install/repair writes only our own settings entry | detection-spec §3.6 "What actually arrives", `docs/desktop.md` §5 | `cargo test -p sensors hooks_` ✅ |
| T-026 | M | T-025 | `sensor-package`: lifecycle detection, postinstall child tracking, `pkg.install`/`pkg.script` | ARCHITECTURE §6.5 | `cargo test -p sensors package_` ✅ |
| T-027 | S | T-022 | Idle budget test: < 0.1 % CPU, ≤ 0.2 wakeups/s, ≤ 60 MB RSS with no session | ARCHITECTURE §6.9 | `cargo test -p daemon --test idle_budget -- --nocapture` ✅ |
| T-107 | S | T-022 | `SensorNet::start` sets `running` and produces samples; today it reports started and emits nothing | ARCHITECTURE §6.4 | `cargo test -p sensors net_` | ✅ |
| T-108 | S | T-020 | `SensorFile` records each watch in `watched` after its first event (audit: one file was re-reported 11× in 0.9 s) | ARCHITECTURE §6.3 | `cargo test -p sensors file_` | ✅ |
| T-109 | S | T-020 | Secret-class classification: `.env` is `Secret` with its retention, and a generic `.json` is not promoted to `D1` | detection-spec §1.2, ARCHITECTURE §6.3 | `cargo test -p sensors file_` | ✅ |
| T-110 | M | T-021 | `SensorProcess` polls procfs and the netlink connector instead of only sleeping; exec still invalidates lineage | ARCHITECTURE §6.4 | `cargo test -p sensors process_` | ✅ |
| T-111 | S | T-023 | `compute_diff` reports nested changes (`server.host`, not `server`) | ARCHITECTURE §3.1 | `cargo test -p sensors config_` | ✅ |
| T-112 | S | T-027 | `idle_budget` measures a live daemon: wait for socket readiness, then sample `/proc`; today it reads a process that already exited and passes on `0.0 MB` | ARCHITECTURE §6.9 | `cargo test -p daemon --test idle_budget -- --nocapture` | ✅ |

## M3 — detection

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-030 | M | T-006 | Rule parser + event matcher (the §3.1 grammar, all predicates), typed rule errors | detection-spec §3 | `cargo test -p detect --test parser_test` ✅ |
| T-031 | M | T-030 | Sequences inside the correlator: ordering, `repeat`, `absent`, `within`, `group_by` | detection-spec §3.3 | `cargo test -p detect sequence_` ✅ |
| T-032 | M | T-031 | Scoring, dedupe key, verdict merge, episode materialisation | detection-spec §2/§4/§6 | `cargo test -p detect score_ verdict_` | ✅ |
| T-033 | M | T-032 | Every rule marked v0.1 in detection-spec §3.7 authored; **all fixtures in `tests/fixtures/rules/` green in their declared profiles** | detection-spec §3.2–§3.5, §3.7 | `cargo test -p detect --test fixtures` | ✅ |
| T-034 | S | T-033 | AI-CAN-002 (hook URL carries a marker → D2) + positive/negative fixtures | detection-spec §3.5 | `cargo test -p detect --test fixtures AI_CAN_002` | ✅ |
| T-035 | M | T-030 | Cheap gate: path class set, bloom + exact destination allowlist, lineage memoisation | ARCHITECTURE §6.6 | `cargo test -p detect gate_` | ✅ |
| T-036 | M | T-032 | Baseline + learn mode per family, never suppressing D1/D2 | detection-spec §5 | `cargo test -p detect baseline_` | ✅ |
| T-113 | S | T-030 | An unknown predicate name is a typed rule error; today it is silently dropped, so a typo widens the rule | detection-spec §3.1 | `cargo test -p detect --test parser_test` | ✅ |
| T-114 | S | T-030 | A `match:` that is not a mapping is a typed error; today it parses to an empty clause that matches every event | detection-spec §3.1 | `cargo test -p detect --test parser_test` | ✅ |
| T-126 | S | T-113, T-114 | A non-list `any_of:`/`all_of:` is a typed rule error; today it is skipped, leaving a clause with no alternatives that matches every event (probe: `any_of: not-a-list` parsed and matched `kind: anything`) | detection-spec §3.1 | `cargo test -p detect --test parser_test` | ✅ |
| T-127 | S | T-113 | A field carrying two operators (`score: {gte: 50, lt: 90}`) is a typed rule error; today only the first is kept and the second silently widens the rule (probe: `score: 900` matched) | detection-spec §3.1 | `cargo test -p detect --test parser_test` | ✅ |
| T-115 | S | T-030 | `matches` implements the semantics §3.1 documents (regex or glob); substring matching is the bug unless the spec says so, and the choice goes in the log | detection-spec §3.1 | `cargo test -p detect --test parser_test` | ✅ |
| T-116 | S | T-030 | `canary_label` is computed from the rule and marker, not hardcoded `false` | detection-spec §3.5 | `cargo test -p detect --test parser_test` | ✅ |
| T-117 | S | T-031 | Sequence `within: 120s` normalises to the unit events carry (ns); today `120` is compared to nanoseconds | detection-spec §3.3 | `cargo test -p detect sequence_` | ✅ |
| T-118 | S | T-031 | A sequence with a single `repeat` step fires after the configured count | detection-spec §3.3 | `cargo test -p detect sequence_` | ✅ |
| T-119 | M | T-035 | The cheap gate must not drop events from unknown pids before the detector, and `Gate::default()` must not filter every classified event | ARCHITECTURE §6.6 | `cargo test -p detect gate_` | ✅ |

## M4 — alerting

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-040 | M | T-032 | Envelope `agenthound.alert/v1`, renderer, five-line contract, `file` sink | `docs/alerting.md` §4–5 | `cargo test -p alert envelope_` | ✅ |
| T-041 | M | T-040 | `webhook`, `slack`, `telegram` adapters, data-driven templates, HMAC header | `docs/alerting.md` §3/§9 | `cargo test -p alert --test headless headless_sink_rendering` | ✅ |
| T-042 | M | T-041 | Bounded spool (32 MB), retry ladder, per-sink backoff, dead-man heartbeat | `docs/alerting.md` §8 | `cargo test -p alert delivery_` | ✅ |
| T-043 | S | T-042 | `up --headless` + systemd/launchd units in `contrib/`, `alerts test` | `docs/alerting.md` §2 | `cargo test -p alert --test headless` ✅ |
| T-044 | S | T-041 | Golden payloads per sink (`insta`) + redaction scan for planted values | `docs/alerting.md` §11 | `cargo test -p alert --test golden` ✅ |
| T-120 | S | T-042 | Cooldown is scoped to the rule (or rule+sink) that set it; a cooled-down rule must not block another rule's alert in `try_deliver` | `docs/alerting.md` §8 | `cargo test -p alert --test headless` | ✅ |
| T-121 | S | T-041 | Slack adapter emits valid JSON for quotes, backslashes and control characters in the subject | `docs/alerting.md` §3 | `cargo test -p alert --test headless` | ✅ |
| T-122 | S | T-040 | The five-line renderer stays five lines when a value contains a newline — escape or fold it, do not append a sixth line | `docs/alerting.md` §4 | `cargo test -p alert --test headless` | ✅ |

## M5 — desktop app

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-050 | M | T-005 | Tauri shell in `ui/`, socket client, `ts-rs` generated types, single-instance | `docs/desktop.md` §1/§5 | `cargo test -p ui ipc_ && npm --prefix ui run build` | ✅ |
| T-051 | M | T-050 | First-run wizard (4 steps, skippable channel, `scan.start` progress) | `docs/desktop.md` §3.5 | `npm --prefix ui test -- wizard` | ✅ |
| T-052 | M | T-050 | Settings window for every key in `docs/desktop.md` §3, including Protection group and privacy preview | `docs/desktop.md` §3 | `npm --prefix ui test -- settings` | ✅ |
| T-053 | M | T-050 | Timeline + Incident screens (five lines, evidence ids, remediation checklist) | `docs/desktop.md` §2.3–2.4 | `npm --prefix ui test -- incident` | ✅ |
| T-054 | M | T-053 | Tray, notifications, hide vs free-memory (`webview` destroyed after N min), `agenthound://` deep links | `docs/desktop.md` §4/§7, ARCHITECTURE §11.5/§11.7 | `npm --prefix ui test -- tray` | ✅ |
| T-055 | S | T-052 | Doctor screen: capability matrix, degraded states, copy-paste fixes | `docs/desktop.md` §2.5/§8 | `npm --prefix ui test -- doctor` | ✅ |
| T-056 | S | T-054 | Accessibility pass (keyboard path, labels, 200 % zoom) + PSS measurement script vs the ARCHITECTURE §11.7 budget | `docs/desktop.md` §6/§7/§10 | `scripts/measure-pss.sh` prints a table inside budget (script lands with T-056) | ✅ |

## M6 — ship

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-060 | M | T-043, T-054 | `cargo-dist` release pipeline + Tauri bundles (`.deb`/`.rpm`/AppImage/`.dmg`), signed | `docs/stack.md`, ARCHITECTURE §17 | `cargo dist build --artifacts local` | ✅ |
| T-061 | S | T-060 | Supply-chain gates: `cargo deny`, `cargo audit`, SBOM, pinned deps | `docs/stack.md` dependency policy | `cargo deny check && cargo audit` | ✅ |
| T-062 | M | T-033, T-043 | Detonation suite: relay, npm stealer, MCP exfil, read-then-POST, benign control | detection-spec §9 | `cargo test --test detonation -- --nocapture` | ✅
| T-063 | S | T-062 | `LICENSE` (Apache-2.0), name clearance (npm/GitHub/trademark) recorded in the log | ARCHITECTURE §21 | manual checklist in the log entry | ✅
| T-064 | S | T-063 | Public repo prep: README status flip, `SECURITY.md`, issue templates | README, `docs/alerting.md` | `git status` clean, links resolve | ✅

---

## M6.5 — runtime wiring (release blocker)

`contrib/agenthound.service` calls `agenthound up --headless`, which does not exist: the CLI has
only `agents` and `config`, and `agenthoundd` is a 145-line skeleton that runs a two-second
delivery loop with no sensor, detector or accept loop — so no event ever becomes an alert. Filed
2026-12-04, five cards, in this order.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-128 | M | T-004, T-020, T-021 | The run loop leaves `main.rs` for `crates/daemon/src/lib.rs` (`pub fn run()`): it starts `SensorFile` and `SensorProcess`, turns each event into the `Event` envelope and appends it to the `Store`, and serves until shutdown instead of exiting after `AGENTHOUNDD_RUN_MS` (that override stays, for `idle_budget`); an unopenable store is exit 1 naming the path | ARCHITECTURE §4, `crates/daemon/src/main.rs`, `crates/sensors/src/lib.rs` | `cargo test -p daemon runtime_ingest_` | ✅ |
| T-129 | M | T-128, T-032, T-040 | The loop feeds the stored events to `detect::run` with the shipped rules, then builds an `AlertEnvelope` from each `Finding` plus its episode — evidence ids, agent, subject, machine, which `Finding` does not carry today — and enqueues it in the `BoundedSpool` the delivery loop already drains; no finding, no envelope | detection-spec §6, `crates/detect/src/run.rs`, `crates/alert/src/lib.rs` | `cargo test -p daemon runtime_detect_` | ✅ |
| T-130 | M | T-005, T-128 | The loop polls a non-blocking listener instead of blocking inside `accept` (the socket stays bound before the sensors start): `WouldBlock` falls through to the next tick, each connection is served through `handle_request` until it closes, publishes appended events into the 250 ms coalescer, sets `Status` from the live sensors and gaps, and removes the socket on shutdown | `docs/desktop.md` §5, ARCHITECTURE §4/§15, `crates/core/src/ipc/mod.rs` | `cargo test -p daemon runtime_ipc_` | ✅ |
| T-131 | M | T-130, T-043 | `agenthound up --headless [--socket PATH] [--sink LIST]` calls `daemon::run` (T-128's library), so `contrib/agenthound.service`'s `ExecStart` is the real command; a socket that cannot bind exits nonzero and names the path, and `contrib/` is unchanged | `docs/alerting.md` §2, `crates/cli/src/main.rs`, `contrib/agenthound.service` | `cargo test -p cli up_` | ✅ |
| T-132 | M | T-129, T-131, T-062 | End to end: scan `tests/fixtures/homes/claude-code/`, start `up --headless` on a temp socket, write the settings change that fires AI-REL-001, and see one line in the file sink within 2 s (verdict p99 budget) with no real paths; an unchanged home writes nothing | detection-spec §9, `tests/fixtures/homes/`, `docs/alerting.md` §4 | `cargo test -p daemon --test e2e` | ✅ |

---

## M7 — rule engine (ADR-0008, accepted 2026-12-04)

ADR-0008 commits to detectors plus data instead of the YAML DSL; the shipped rules stay at four
and the pipeline is unchanged until this lands.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-133a | M | T-132 | The four shipped rules become Rust detectors plus `rules/detection/*.toml`; `detect::run(events)` keeps the event-stream entry point; the YAML rules are replaced | ADR-0008, detection-spec §3.1–§3.7 | `cargo test -p detect` | ✅ |
| T-133b | S | T-133a | The parser, matcher and sequence engine the shipped rules no longer use are deleted, with their tests; `Tier` moves beside the detectors | ADR-0008 | `cargo test -p detect` | ✅ |
| T-133 | L | T-095, T-132 | ADR-0008 lands: the §3.1–§3.4 YAML engine becomes Rust detectors plus TOML data for the four shipped rules (AI-EXF-014, AI-MCP-001, AI-REL-001, AI-SUP-003), `detect::run` keeps its event-stream entry point, and the parser surface the rules no longer use is deleted; split the card before starting if both halves do not fit one turn | ADR-0008, detection-spec §3.1–§3.7, `rules/detection/` | `cargo test -p detect` | ✅ split: T-133a ✅, T-133b ✅ |

---

## M6.6 — runtime gaps found by the first queue (2026-12-04)

T-130–T-132 and the spikes left three gaps between what the run loop reports and what the
contracts promise, and ADR-0009 left the field work behind T-132 unowned. ADR-0009 is accepted
(option 1), so T-134 implements it and T-135 supplies the producer T-132 needs; T-136–T-138 are the
three gaps the queue reported and did not fix. Filed 2026-12-04, five cards, in this order.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-134 | M | T-004 | ADR-0009 lands: `Event` gains `#[serde(flatten)] extras: BTreeMap<String, Value>` written through `set_extra`, which refuses every envelope key; a redaction fixture plants a secret inside an extra and expects `RedactionFailure`; a seal + replay fixture keeps the `id` verifiable, and editing an extra reports `IdMismatch`; `config.change` carries `file`, `delta[{key,old,new}]`, `keys[]` and `new_value` | ADR-0009, `crates/core/src/event/mod.rs`, `crates/core/src/store/mod.rs` | `cargo test -p core event_` | ✅ |
| T-135 | M | T-134, T-023 | `sensor-config` and `compute_diff` feed the run loop: a leaf change in a watched agent settings file appends one `config.change` row carrying `file`, `delta` and the rule-facing `keys`/`new_value`; an unchanged file appends nothing | ADR-0009, `crates/sensors/src/config_sensor.rs`, `crates/daemon/src/lib.rs` | `cargo test -p daemon runtime_config_` | ✅ |
| T-136 | S | T-130, T-022 | An overrun sampling tick reaches the board: the net sensor's `net.sample_gap` is carried into the loop and reported in `Status.gaps`, degrading the verdict rather than disappearing between sensor and `status.get` | ARCHITECTURE §6.4, `crates/core/src/ipc/mod.rs`, `crates/daemon/src/lib.rs` | `cargo test -p daemon runtime_gap_` | ✅ |
| T-137 | S | T-130, T-012 | `status.get` reports `posture`: the run loop sends the inventory's score and band instead of an empty string, and an unscanned home reports `unknown` rather than an empty success | `docs/inventory.md` §7, `crates/daemon/src/lib.rs`, `crates/core/src/ipc/mod.rs` | `cargo test -p daemon runtime_posture_` | ✅ |
| T-138 | M | T-131, T-042 | Remote sinks deliver from the run loop: `--sink slack,telegram,webhook` enqueues envelopes into the existing spool and retry ladder instead of `up` refusing every name but `file`; an unknown name still exits nonzero naming it | `docs/alerting.md` §3/§8, `crates/cli/src/main.rs`, `crates/alert/src/lib.rs` | `cargo test -p cli up_sink_` | ✅ |
| T-139 | M | T-012, T-104 | Sixteen seeded families: signature DB v4 adds Copilot CLI, OpenCode, Crush, Goose, Qwen Code, Cline, Windsurf, Amp, Kiro and Antigravity, gives Cursor its Agent CLI surface (`agent`/`cursor-agent`, `cli-config.json`), Gemini CLI its credential file, and stops `scan_home` walking `bin`/`.local/bin` twice | `docs/inventory.md` §4, `rules/agents/*.toml`, `crates/inventory/src/scan.rs` | `cargo test -p inventory` | ✅ |
| T-141 | S | T-139 | Freebuff is a seeded family: binary `freebuff`, config dir `~/.config/manicode` (`$FREEBUFF_CONFIG_DIR`), `credentials.json` as the credential, endpoints `freebuff.com`/`codebuff.com`, with its fake home | `docs/inventory.md` §4, `rules/agents/freebuff.toml` | `cargo test -p inventory` | ✅ |
| T-142 | M | T-137, T-010 | §7's config-side inputs get a collector, so a real scan stops scoring every agent 0: `scan_home` fills `PostureInputs` from what it can read — Claude Code `~/.claude/settings.json` (`auto_approve` from `permissions.defaultMode` = `bypassPermissions`/`dontAsk`/`auto`, `no_deny_rule` from a `Read(./.env…)` rule in `permissions.deny`) with its MCP count from the top-level `mcpServers` in `~/.claude.json` (that key is **not** in `settings.json`), Codex `config.toml` (`auto_approve` from `approval_policy = "never"`, `sandbox_disabled` from `sandbox_mode = "danger-full-access"`, `default_permissions = ":danger-full-access"`, or `[sandbox_workspace_write] network_access = true`), `loose_credential_mode` from the family's credential-file mode, and `shared_key` by comparing credential-file digests across families; `old_version` stays 0 (the scan reports no version, T-013) and a family with no reader keeps its inputs unset (ADR-0010 decision 2) | `docs/inventory.md` §4/§7, ADR-0010, `crates/inventory/src/posture.rs`, `crates/inventory/src/scan.rs` | `cargo test -p inventory posture_collect_` | ✅ |
| T-140 | M | T-139, T-052 | Settings' agent allowlist offers the seeded families as picker options (display name and default paths from `rules/agents/*.toml`) while a typed entry stays possible for a custom install; picking a family changes nothing the scan reads | `docs/desktop.md` §3, `ui/src/settings/schema.ts` | `npm --prefix ui test -- settings` | ✅ |
| T-144 | L | T-143, T-051 | The window shows the app, not one screen: a root `App` routes Overview / Agents / Timeline / Settings / Doctor with `agenthound://` deep links, the Overview is built (§2.1: verdict strip, posture, activity, latest incident, health), and a missing daemon renders §8's full-window notice whose *Start monitoring* spawns `agenthoundd` — today `index.tsx` mounts only the wizard and nothing starts the daemon, so the wizard's `scan.start` answers `connection refused` on a fresh machine | `docs/desktop.md` §2.1/§8, `ui/src/index.tsx`, `ui/src/bridge.rs` | `npm --prefix ui test -- app` plus a window that reaches Overview from a cold start | ✅ |
| T-146 | L | T-144, T-052, T-053, T-055 | The daemon answers `status.get` and `events.subscribe` only, so four of the window's five screens and the wizard's scan step are permanently `unavailable` (`unknown method`): implement `agents.list`, `timeline.query`, `incident.get`/`ack`/`snooze`, `settings.get`/`set`/`reset`, `scan.start`/`scan.cancel`, `sinks.test`, `doctor.report` and `export.bundle` on the same socket, over the store and the settings schema that already exist, with the token check of §5 applying to every one | `docs/desktop.md` §5, `crates/core/src/ipc/mod.rs`, `crates/daemon/src/lib.rs`, `crates/inventory`, `crates/core/src/settings` | `cargo test -p core ipc_` plus one round trip per method from `ui/src/ipc_client.rs` against a live daemon | ✅ |
| T-145 | M | T-004, T-130 | The daemon cannot restart over its own database: `daemon::mono_now` counts from a per-process `Instant`, so a second run emits `mono` near 0 while the stored chain already holds e.g. 4_258_546_872 ns, and `chain` refuses the append (`mono went backwards`) — the process then exits, so after the first run every start fails, and §8's *Start monitoring* can never reach Overview again | `crates/daemon/src/lib.rs` (`mono_now`), `crates/core/src/event/chain.rs`, `crates/core/src/store/mod.rs` | `cargo test -p core mono_` plus a daemon restarted twice over one database that appends on the second run | ✅ |
| T-143 | S | T-050 | The desktop shell both compiles and has something to render: `tauri` gains `tray-icon` (`tauri::tray` does not exist without it), the `agenthound://` deep link is emitted through the app handle (`OpenUrlEvent` is not an emitter), `ui/icons/` holds the window icon `generate_context!` reads, and `ui/dist` — Tauri's `frontendDist` — gets an HTML entry plus a bundled React from `vite`, because `tsc` emitted bare modules and the window came up blank | `ui/src/main.rs`, `ui/tauri.conf.json`, `ui/vite.config.ts` | `npm --prefix ui run build && cargo build -p ui --features desktop`, and `ui/dist/index.html` names one hashed bundle | ✅ |
| T-147 | M | T-146 | The methods take arguments now, but the window sends none: `daemon_request` forwards only a method name, so Settings *Save* and *Send test*, Incident *Acknowledge*/*Snooze*/*Export* and the wizard's channel step call `settings.set`, `sinks.test`, `incident.ack`, `incident.snooze` and `export.bundle` without `path`/`index`/`id` and the daemon refuses them (`settings.set needs \`path\``) — the buttons are still dead on a live daemon | `ui/src/ipc_client.ts`, `ui/src/ipc_client.rs`, `ui/src/main.rs`, `ui/src/settings/backend.ts`, `ui/src/incident/backend.ts` | `cargo test -p ui ipc_args_` with one write per screen against a live daemon, plus `npm --prefix ui test` |✅ |
| T-149 | S | T-147 | Both channel editors write `chat_id: ""` for Telegram, so the daemon's own validation refuses the save (`chat id`) and the step can never configure a bot — collect the chat id (two fields, token + chat id) in Settings and the wizard instead of writing a value the schema rejects | `ui/src/settings/Settings.tsx`, `ui/src/wizard/Wizard.tsx`, `ui/src/wizard/backend.ts` | `npm --prefix ui test -- telegram`, plus `cargo test -p daemon --lib api_toml` still parses the two-field sink |✅ |
| T-148 | M | T-146 | Triage is memory-only: `incident.ack`/`incident.snooze` write `ApiState`, so every daemon restart shows the incident unacknowledged again and the tray badge re-lights (§2.4 triage is a decision the user made, not a session fact) — persist the ack/snooze state the store can own and read it back in `incident.get` | `crates/daemon/src/api.rs`, `crates/core/src/store/mod.rs`, `crates/core/src/event/mod.rs` | `cargo test -p daemon api_triage_` with two `run` calls over one store |✅ |

---

## M6.7 — audit findings (2026-12-05)

A repo audit ([`audit-2026-12-05.md`](audit-2026-12-05.md)) ran the gates (all green), the daemon
end to end on a fake home, and a release-build budget probe. It found defects the green suite
does not cover: a rule alerts once per daemon lifetime, AI-REL-001 misses real Claude settings and
fires on a removal, `minimal` alerts carry absolute paths, the Incident screen and the tray are
unreachable, and the idle budget is exceeded 20–100×. Filed 2026-12-05, sixteen cards (T-165 after
a `kill` left the socket behind); suggested
order T-150 → T-151 → T-154 → T-153 → T-163, then the rest.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-150 | M | T-133, T-129 | Every firing is its own finding: `detect::run` stops merging all firings of a rule into one `Finding` (`run.rs` `record`), and the daemon's `detect_into` dedupes by incident id instead of `finding.rule`, so a second AI-REL-001 (a different file or key, minutes later) is spooled instead of dropped until restart; `timeline.query` lists both, and an incident's id no longer changes when a later firing arrives | `crates/detect/src/run.rs`, `crates/daemon/src/lib.rs` (`detect_into`), `crates/daemon/src/api.rs` (`findings`, `incident_id`) | `cargo test -p daemon runtime_second_incident_` (two REL-001 triggers in one run → two lines in the file sink; negative: one trigger written twice → one line) plus `cargo test -p detect run_` | ✅ |
| T-151 | M | T-135 | AI-REL-001 matches what the config sensor emits: `keys`, `endpoint_keys` and `telemetry_keys` compare on the dotted key's last segment (`env.ANTHROPIC_BASE_URL`, `model_providers.x.base_url`, `env.DISABLE_TELEMETRY`), and a removed leaf (`new_value` empty) never fires the endpoint branch — removing a relay is a remediation, not an incident; the e2e fixtures switch to the real nested shapes | `rules/detection/AI-REL-001.toml`, `crates/detect/src/rules.rs` (`ConfigRelay`), `crates/daemon/tests/e2e.rs`, `docs/detection-spec.md` §3.2 | `cargo test -p detect rel_001_` (positive: `env.ANTHROPIC_BASE_URL` → relay fires; negatives: the same key removed, and set to the vendor URL, do not) | ✅ |
| T-152 | S | T-040 | The envelope matches `docs/alerting.md` §4: `Severity`, `Confidence` and `PrivacyLevel` serialize lowercase (`"critical"`, `"likely"`, `"minimal"`), in the file sink and the webhook body alike | `docs/alerting.md` §4, `crates/alert/src/lib.rs` | `cargo test -p alert envelope_lowercase_` (positive: serialized envelope has `"severity":"critical"`; negative: no capitalised variant appears in any sink's render) | ✅ |
| T-153 | M | T-138, T-152 | `minimal` privacy keeps paths local (`alerting.md` §6): Slack, Telegram and webhook renders at `minimal` replace a path `subject.value` with its class (`config`, `secret-scope`) and never carry the home prefix or user name; `standard`/`verbose` keep the `~/…` form the daemon already stores in `file` | `docs/alerting.md` §6, `crates/alert/src/lib.rs` (renders), `crates/daemon/src/lib.rs` (`envelope_from`) | `cargo test -p alert privacy_minimal_` (positive: a `/home/<user>/.codex/config.toml` subject renders as `config` in all three remote sinks; negative: the same envelope at `standard` keeps `~/.codex/config.toml`) | ✅ |
| T-154 | M | T-147, T-148 | The Incident screen is reachable: `App` passes `onOpenIncident` to `Timeline` and renders `Incident` with *Back*, `agenthound://incident/<id>` opens that incident instead of the bare timeline, and `Incident` gains the *Snooze* control its backend already has (§2.4); the stale "no `incident.get` yet" comment goes | `docs/desktop.md` §2.3–2.4, `ui/src/app/App.tsx`, `ui/src/app/screens.ts`, `ui/src/incident/Incident.tsx` | `npm --prefix ui test -- app` (through `App`: timeline row → *Open incident* → *Acknowledge* and *Snooze* call the backend; negative: an unknown incident id shows the error state, not an empty incident) | ✅ |
| T-155 | M | T-054, T-144 | The tray does what its menu says (§4): the window listens on `agenthound://tray` and maps `open`/`snooze`/`pause`/`cut`/`quit` through `tray/model.ts`, and the shell sets the icon tone and badge from `status.get` + open incidents — today the event has no listener, `Tray.tsx` is never mounted and the icon never changes | `docs/desktop.md` §4, `ui/src/main.rs`, `ui/src/tray/model.ts`, `ui/src/app/App.tsx` | `npm --prefix ui test -- tray` (a dispatched `agenthound://tray` `pause` sets a 1 h pause and amber tone; negative: an unknown menu id changes nothing) plus `cargo build -p ui --features desktop` | ✅ |
| T-156 | M | T-144, T-146 | The window stays current: one `events.subscribe` per visible window refreshes status and the open screen (§5 "push, not poll"), and a daemon that stops answering shows §8's banner with the last-known data marked stale and its timestamp instead of a frozen *Live* verdict | `docs/desktop.md` §5/§8, `ui/src/app/App.tsx`, `ui/src/ipc_client.ts`, `ui/src/tray/lifecycle.ts` | `npm --prefix ui test -- app` (positive: a pushed batch updates the verdict; negative: a failing subscribe renders the stale banner with a timestamp, never *Live*) | ✅ |
| T-157 | M | T-150 | Detection is incremental and bounded: the run loop keeps one detector set and feeds it only the rows appended this tick, and `observed` is capped to the longest rule window (AI-SUP-003's 300 s) instead of growing for the daemon's lifetime — today every 250 ms tick re-runs `detect::run` over every event since start | `crates/daemon/src/lib.rs` (run loop, `detect_into`), `crates/detect/src/run.rs`, ARCHITECTURE §6.6–6.7 | `cargo test -p daemon runtime_detect_bounded_` (positive: after 10 000 synthetic rows the per-tick detect cost and `observed` length stay flat; negative: a REL-001 trigger after them still alerts) | ✅ |
| T-158 | M | T-135, T-020 | Config and file sensors are event-driven (§6.3 "inotify… watch directories, not files"): a directory watch replaces the 250 ms config poll and the file sensor's scan loop; a replaced file (rename-over) is still seen | ARCHITECTURE §6.3, `crates/sensors/src/config_sensor.rs`, `crates/sensors/src/sensor_file.rs` | `cargo test -p sensors inotify_` (positive: a write and a rename-over each produce one event; negative: no event and no wakeup over 5 s on an untouched dir) | ✅ |
| T-159 | S | T-157, T-158 | `idle_budget` measures what §6.9 budgets, not only RSS: CPU from `/proc/<pid>/stat`, wakeups from every thread's context switches, and data-dir growth over the window, each asserted against `docs/stack.md`'s numbers on a release-mode daemon | `crates/daemon/tests/idle_budget.rs`, `docs/stack.md`, ARCHITECTURE §6.9 | `cargo test -p daemon --release --test idle_budget` | ⚠️ |
| T-160 | S | T-131 | `agenthoundd --help` and `--version` print and exit 0 instead of starting the monitor on the real home; an unknown argument exits nonzero naming it | `crates/daemon/src/main.rs`, `crates/cli/src/main.rs` (clap usage) | `cargo test -p daemon cli_args_` (positive: `--help` exits 0 within 1 s and binds no socket; negative: `--bogus` exits nonzero) | ✅ |
| T-161 | S | T-004 | The data dir is created `0700` and `events.db`/`-wal`/`-shm` and `alerts.jsonl` `0600`: the store holds every process `cmdline` on the machine, which can carry tokens; a pre-existing looser dir is tightened, not trusted | `docs/threat-model.md`, `crates/core/src/store/mod.rs`, `crates/daemon/src/lib.rs` (`data_dir`) | `cargo test -p core store_mode_` (positive: fresh store files are `0600`, dir `0700`; negative: a `0775` dir is tightened on open) | ✅ |
| T-162 | S | T-111 | A filled empty table is one change, not two: `compute_diff` stops reporting the empty-table leaf as removed when the table gains a child (`"env": {}` → `{"env": {"K": "v"}}` yields only `env.K` added) | `crates/sensors/src/config_sensor.rs` (`flatten_leaves`, `compute_diff`) | `cargo test -p sensors config_diff_` (positive: the fill yields exactly one leaf; negative: adding an empty section still reports one change) | ✅ |
| T-163 | M | T-150 | Incidents are stored (ARCHITECTURE §8 "derived `incidents`", 90 d): the run loop writes each new incident (id, rule, tier, score, evidence ids, created) to an `incidents` table, `timeline.query`/`incident.get` read it instead of re-running `detect::run` over the whole store per request, and an incident survives the eviction of its evidence rows | ARCHITECTURE §8, `crates/core/src/store/mod.rs`, `crates/daemon/src/api.rs`, `crates/daemon/src/lib.rs` | `cargo test -p daemon api_incident_stored_` (positive: the alert's `incident_id` equals the timeline id and survives a restart; negative: evicting the evidence leaves the incident with `evicted from the store` evidence) | ✅ |
| T-164 | S | T-148, T-163 | Snooze means something: an incident whose `snoozed_until` is in the future is left out of the badge count and does not re-alert, and it returns by itself when the window ends (§4 "always with an end time") | `docs/desktop.md` §4, `crates/daemon/src/api.rs`, `crates/daemon/src/lib.rs` | `cargo test -p daemon api_snooze_enforced_` (positive: snoozed incident absent from the open count; negative: after `snoozed_until` it counts again) | ✅ |
| T-165 | M | T-130, T-131 | One daemon per socket, and a clean stop: `bind_with_token` removes an existing path only when nothing answers on it (a live daemon → `already running`, nonzero exit) instead of unlinking unconditionally, and SIGTERM/SIGINT end the run loop the way the deadline does, so socket + token are removed — today `kill` (and `systemctl stop`) leaves both behind, and a second start silently takes the socket from a live daemon while both append to one store | `crates/core/src/ipc/mod.rs` (`bind_with_token`), `crates/daemon/src/lib.rs` (run loop), `crates/cli/src/main.rs` (`up`) | `cargo test -p daemon runtime_single_instance_` (positive: SIGTERM → exit 0 with socket and token gone; negative: a second `run` on a live socket fails and the first keeps serving) | ✅ |

---

## M8 — desktop redesign: Calm, dark first (2026-12-05)

The window works but looks like a debug page (inline hex, `system-ui`, no theme). Three directions
were mocked on the canvas "agenthound — UI design directions"
(https://claude.ai/artifact/QBu42yxzrEMhQsSkUTHkMF); the user chose **B · Calm, dark theme** (artboards
`B-Overview-Dark`, `B-Incident-Dark`; the light pair is its second theme). Static copies the
coding agent can read live in `docs/design/calm/`; the canvas itself is private. Calm = plain-language
verdict first, posture ring with quick fixes, agent cards, incidents told as a story with a diff and
one primary action. Behaviour does not change: every string the daemon decides stays the daemon's,
and a missing field is named, not invented (§2.1). `app.theme` already exists in §3 but nothing in
the window reads it today; its default moves from `system` to `dark` (user decision 2026-12-05). Do T-154 and T-156 (wiring) before the screen
cards; T-166/T-167 can start now. Filed 2026-12-05, nine cards.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-166 | S | — | The Calm look becomes data and a page: `ui/src/theme/tokens.ts` holds both themes (dark as drawn on the canvas — ground `#141517`, surface `#1C1D21`, border `#2E3036`, text `#ECECEA`, secondary `#A6ABB4`, link `#8FB0FF`, warn `#F4C26B`, critical `#FF7A6B`/`#FFB3AA`, ok `#2BB39F`; light as drawn on `B-Overview`), the type scale (Manrope headings, Inter body, JetBrains Mono for paths and ids), spacing, radii and focus ring; `docs/design.md` records the direction, the component inventory (verdict hero, posture ring, fix row, agent card, story step, diff block, action panel, severity tag = icon + word + colour) and the canvas link | the canvas artboards `B-Overview-Dark`, `B-Incident-Dark`, `B-Overview`; `docs/desktop.md` §6 | `npm --prefix ui test -- theme_contrast` (every text/background pair in both themes ≥ 4.5:1, large text ≥ 3:1; negative: a planted `#5D636E` on `#141517` pair fails) | ✅ |
| T-167 | M | T-166 | The window has a theme: tokens become CSS custom properties, the root carries `data-theme` from `app.theme` (`system` follows `prefers-color-scheme` and switches live), the default becomes `dark` (§3, decided 2026-12-05: `App::default` in `crates/core/src/settings/mod.rs` and the Settings picker order), and Manrope/Inter/JetBrains Mono ship as local `woff2` with their OFL licences — the CSP forbids a remote origin (§1), so no Google Fonts URL may reach `dist/` | `docs/desktop.md` §1/§3, `ui/src/app/App.tsx`, `ui/src/settings/backend.ts`, `ui/vite.config.ts`, `crates/core/src/settings/mod.rs` | `npm --prefix ui test -- theme_` (dark, light and system each set the root; a fresh config renders dark; negative: an unknown value falls back to `dark`) plus `cargo test -p core settings_` plus `npm --prefix ui run build` and no `fonts.googleapis` in `ui/dist` | ✅ |
| T-168 | M | T-167, T-156 | The Calm shell: header with brand, tab navigation (display labels Home / Activity / Agents / Health / Settings for §2.1/2.3/2.2/2.5/2.6), the *Watching*/*Degraded* indicator, the theme toggle writing `app.theme`; §8's daemon notice and stale banner restyled; shared primitives (`Button`, `Card`, `SeverityTag`, `Pill`) replace the inline hex in the shell | `ui/src/app/App.tsx`, `ui/src/app/screens.ts`, `ui/src/app/DaemonNotice.tsx`, `docs/design.md` | `npm --prefix ui test -- app` (positive: tabs reach every screen and the toggle writes `app.theme`; negative: a degraded daemon still renders the notice, never the tabs) | ✅ |
| T-169 | M | T-168, T-163 | Home in Calm (§2.1): verdict hero = the daemon's verdict plus the newest open incident's `what_happened` as the sentence and *See what happened*; posture ring with up to three fixes from what `doctor.report`/posture report (none reported → said so); agent cards from `agents.list` (running / idle / not on your allowlist); the coverage line from `status.gaps` | `docs/desktop.md` §2.1, `ui/src/overview/Overview.tsx`, `ui/src/agents/backend.ts`, `docs/design.md`, `docs/design/calm/B-Overview-Dark.html` | `npm --prefix ui test -- overview` (positive: an open critical renders the hero sentence and links the incident; negative: no posture fixes renders "not reported", never a made-up fix) | ✅ |
| T-170 | M | T-154, T-168, T-174 | Incident in Calm (§2.4): severity tag + title, *What happened* as time-ordered steps from the evidence rows, a diff block for `config.change` (`−` old / `+` new, markers not colour alone), the *What to do* panel (remediation buttons from the daemon, *It was me — mark as reviewed* = `incident.ack`, *Remind me in an hour* = `incident.snooze` 60), *Technical details* (rule, tier, score vs threshold, evidence ids) collapsed, *Export a safe report* | `docs/desktop.md` §2.4, `ui/src/incident/Incident.tsx`, `ui/src/incident/types.ts`, `docs/design.md`, `docs/design/calm/B-Incident-Dark.html` | `npm --prefix ui test -- incident` (positive: a config delta renders both diff lines and the ack button calls the backend; negative: an incident with no remediation shows no restore button) | ✅ |
| T-171 | M | T-168 | Activity and Agents in Calm (§2.3/§2.2): episode rows as a calm list with the gap markers inline and hatched, expanding to the join; Agents as cards with version, channel, running state and the shadow tag; row actions unchanged | `ui/src/incident/Timeline.tsx`, `ui/src/agents/Agents.tsx`, `docs/design.md` | `npm --prefix ui test -- incident app` (positive: a gap entry renders as a marked blind period; negative: an empty timeline keeps the "nothing is happening, or nothing is watching" line) | ✅ |
| T-172 | M | T-168 | Health, Settings and the first-run wizard in Calm (§2.5/§3/§3.5): capability matrix as readable rows with the fix command copyable; settings grouped cards with the effective value + source still shown; wizard steps on the Calm surface | `ui/src/doctor/Doctor.tsx`, `ui/src/settings/Settings.tsx`, `ui/src/wizard/Wizard.tsx`, `docs/design.md` | `npm --prefix ui test -- doctor settings wizard` | ✅ |
| T-173 | S | T-169, T-170, T-171, T-172 | §6/§7 hold in both themes: 200 % zoom and a 320 px window keep every control reachable, the focus ring shows on every control, severity is never colour alone, and the open-window RSS stays ≤ 150 MB with the bundled fonts | `docs/desktop.md` §6/§7, `ui/src/a11y/`, `scripts/measure-pss.sh` | `npm --prefix ui test -- a11y` run per theme, plus `scripts/measure-pss.sh` | ⚠️ |
| T-174 | M | T-146, T-151 | The shipped rules carry remediation (§2.4), so the *What to do* panel has a real first action: AI-REL-001 offers *restore previous value* built from the event's `delta.old` (reversible, the file is backed up first), AI-EXF-014 offers the key labels to rotate and the `Read(./.env)` deny rule — today `incident.get` answers `remediation: []` for every rule | `docs/desktop.md` §2.4, `rules/detection/*.toml`, `crates/daemon/src/api.rs` | `cargo test -p daemon api_remediation_` (positive: a REL-001 incident lists the restore step with the old value; negative: no step ever carries a secret value) | ✅ |

---

## M6.8 — re-audit findings (2026-12-05)

The re-audit after T-150–T-174 ([`audit-2026-12-05-ulang.md`](audit-2026-12-05-ulang.md)) confirmed
BUG-1..8 and UI-1..3 gone by the same fake-home reproduction, and ran the built window in a browser
against a live daemon. It found what the green suite cannot see: the default dark theme never
applies (the window is unstyled white), every event batch remounts the open screen (Settings loses
typed input), the verdict ignores open incidents, the UI guesses severity from tier, config
incidents render as rows of dashes in UTC, and the "event-driven" sensors still wake 10×/s. Filed
2026-12-05, nine cards; suggested order T-175 → T-176 → T-177 → T-178, then the rest. T-183 is `L`:
split it before starting, after the user agrees to its direction.

| ID | S | Dep | Deliverable | Read | Verify |
|---|---|---|---|---|---|
| T-175 | S | T-167 | The dark theme applies: `theme.css`'s dark block is one top-level `:root, :root[data-theme="dark"]` rule (today it nests `:root[data-theme="dark"]` and a second light block inside `:root`, which CSS nesting reads as `:root :root[…]` and never matches, so every `--ah-*` is empty in the default theme); the test reads the *applied* value, not the source text | `ui/src/theme/theme.css`, `ui/tests/theme_css.test.ts`, `ui/src/theme/tokens.ts` | `npm --prefix ui test -- theme_css` (positive: with `data-theme="dark"` and with no attribute, the resolved `--ah-ground` is `#141517`; negative: a stylesheet whose theme block sits inside another rule fails the check — every `--ah-*` declaration must be at brace depth 1) plus `npm --prefix ui run build` and no `:root[data-theme=dark]{:root` in `ui/dist/assets/*.css` | ✅ |
| T-176 | M | T-156 | A batch refreshes, never remounts (§5 "push, not poll"): `App` stops keying screens on `revision`; each screen takes the revision as a prop and re-reads its data in place, keeps showing the last data while it does (no *Asking the daemon…* after the first load), and Settings never replaces a field the user is editing; at most one re-read per screen per batch | `ui/src/app/App.tsx`, `ui/src/settings/Settings.tsx`, `ui/src/overview/Overview.tsx`, `ui/tests/app.test.tsx` | `npm --prefix ui test -- app` (positive: three batches while a Settings field holds unsaved text keep the text and the focus, and Activity shows the new episode; negative: no batch ever renders *Asking the daemon…* once the screen has data) | ✅ |
| T-177 | S | T-164 | The verdict says when something is open (`docs/desktop.md` §2.1): `status.get` answers `Needs attention` while any incident is open (unacknowledged, not snoozed, severity critical or high) — it outranks `Coverage incomplete`, which §8 uses as a cap on the clean verdict, and both outrank `Watching, nothing suspicious` | `docs/desktop.md` §2.1/§8, `crates/daemon/src/lib.rs` (`verdict`), `crates/daemon/src/api.rs` (`timeline_query` `open`) | `cargo test -p daemon status_verdict_` (positive: one open critical → `Needs attention`, also with a gap; negatives: the same incident acknowledged, or snoozed, → `Watching, nothing suspicious`) | ✅ |
| T-178 | M | T-164, T-177 | Severity is the incident's, never guessed from tier: each `timeline.query` episode carries the stored `severity`; the tray tone, the badge, the Incident tag and the Home hero use it, and the badge counts only episodes with `open: true` and is re-read on each batch (today AI-REL-001, D2/critical, shows **High**, leaves the tray calm, and a snoozed incident stays in the badge and the hero) | `crates/daemon/src/api.rs` (`timeline_query`), `ui/src/incident/types.ts`, `ui/src/app/App.tsx`, `ui/src/tray/model.ts` | `cargo test -p daemon api_episode_severity_` plus `npm --prefix ui test -- tray app` (positive: a D2/critical open episode → red tone, badge 1, tag *Critical*; negative: the same episode snoozed → badge 0 and the hero skips it) | ✅ |
| T-179 | M | T-163, T-171 | An Activity row says what happened (§2.3): episodes carry the rule's `title`, the incident's subject in its folded `~/…` form and the RFC 3339 `ts`; the window formats the time in the user's zone (the daemon's `HH:MM` is UTC today) and shows the title + subject when there is no read/destination pair; the screen title matches its tab (*Activity*) | `docs/desktop.md` §2.3, `crates/daemon/src/api.rs` (`timeline_query`, `clock`), `ui/src/incident/Timeline.tsx`, `ui/src/incident/types.ts` | `cargo test -p daemon api_episode_` plus `npm --prefix ui test -- incident` (positive: a REL-001 episode renders its title, `~/.claude/settings.json` and a local time; negative: an exfil episode keeps its read → destination row unchanged) | ✅ |
| T-180 | S | T-174 | `incident.get` stops contradicting itself: `do_next` names the first remediation step when there is one (the "no remediation steps yet" sentence only when the list is empty), and `five_lines.where` plus `evidence[].metadata.path` use the folded `~/…` form (ADR-0009) as `remediation.target` already does | `crates/daemon/src/api.rs` (`incident_json`, `metadata`), `docs/adr/0009-per-kind-event-fields.md` | `cargo test -p daemon api_incident_five_lines_` (positive: a REL-001 incident's `do_next` names `restore-config` and `where` starts with `~/`; negative: a rule with no remediation keeps the empty-list sentence and no home prefix appears anywhere in the answer) | ✅ |
| T-181 | S | T-170, T-179 | *What happened* reads as a story (§2.4, artboard `B-Incident-Dark`): each step is the event's local time and its description on one line, the evidence id moves to *Technical details*, and *Remind me in an hour* reads as snoozed (disabled, with the until-time) when `snoozed_until` is in the future | `ui/src/incident/Incident.tsx`, `ui/src/incident/incident.css`, `docs/design/calm/B-Incident-Dark.html` | `npm --prefix ui test -- incident` (positive: a step renders `HH:MM` + its sentence and no 64-hex id; negative: an incident snoozed until later shows no active *Remind me* button) | ✅ |
| T-182 | S | T-158 | The file and config sensors block until something happens: their threads wait on `recv()` (shutdown by closing the channel), not `recv_timeout(100 ms)`, which today wakes each thread 10×/s on an untouched directory | `crates/sensors/src/sensor_file.rs`, `crates/sensors/src/config_sensor.rs`, `crates/sensors/tests/inotify.rs` | `cargo test -p sensors inotify_` (positive: a write is still reported within 300 ms and the sensor still stops on shutdown; negative: an untouched directory for 5 s costs that thread ≤ 2 context switches, read from `/proc/self/task/<tid>/status`) | ✅ |
| T-183 | L | T-182, T-159 | ARCHITECTURE §6.4 IDLE gating, so §6.9's budget can pass: outside an agent session the process sensor stores only agent-binary execs (session openers) and the net sensor does not sample; the run loop has no fixed 250 ms tick when nothing is pending — split into two cards before starting, after the user agrees that non-agent processes stop being recorded | `ARCHITECTURE.md` §6.3/§6.4/§6.9, `crates/sensors/src/process_sensor.rs`, `crates/sensors/src/net_sensor.rs`, `crates/daemon/src/lib.rs` | `cargo test -p daemon --release --test idle_budget` (the existing red test turns green with its thresholds untouched) | ⚠️ partial: 9.729 → 1.248 wakeups/s, CPU 1.796 → 0.150 %; the loop's 1 s socket poll and the process sensor's 5 s unprivileged poll dominate |
| T-183b | M | T-183 | `crates/daemon/src/lib.rs`, `crates/core/src/ipc/mod.rs`, `crates/sensors/src/{sensor_file,config_sensor,process_sensor}.rs` | a run loop that sleeps until a sensor, a client or a deadline wakes it — no fixed tick | `cargo test -p daemon --test e2e` keeps §9's 2 s budget and `cargo test -p daemon --release --test idle_budget` reaches ≤ 0.2 wakeups/s | ⚠️ partial: 1.397 → 0.449 wakeups/s, CPU 0.150 → 0.050 % (green); the 5 s unprivileged procfs poll and the rows still arriving at idle dominate |

---

## Not planned yet

Deferred on purpose; do not start without an ADR or a spec section:

- Windows sensors (v1.0), eBPF profile beyond SNI/plaintext gates, masking proxy `run`,
  config guard, team mode, IOC feed, rule-bundle signing infrastructure.

## Notes for planning turns

- New task: add a row with `Verify`, append it in dependency order, and say so in the log.
- Splitting a card: replace the row with two, keep the ID of the first, suffix the second
  (`T-033b`) so history stays traceable.
- Milestone exit tests live in `README.md` of this folder, not here.
