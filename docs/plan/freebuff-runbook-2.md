# Runbook Freebuff 2 — temuan audit keempat (M6.11)

Satu prompt lengkap per kartu, tinggal salin dan tempel. Dibuat 2026-12-06 dari
[`audit-2026-12-06-keempat.md`](audit-2026-12-06-keempat.md). Runbook pertama
([`freebuff-runbook.md`](freebuff-runbook.md), fase 0–H) sudah selesai; file ini tidak menggantinya,
hanya melanjutkan.

**Posisi saat runbook ini ditulis:** semua kartu fase 0–H sudah di-commit (terakhir T-241,
`693f31d`). `main` = T-209 (`e325719`). Kartu M6.11 dan runbook ini ada di branch
`plan/audit4-2026-12-06`, dan **No 1 (T-246) mulai dari branch itu.**

## Cara pakai

1. **Satu kartu = satu sesi Freebuff yang bersih.** Salin satu blok prompt, tempel, tunggu laporannya.
2. **Ikuti urutan nomor, bukan urutan ID.** Setiap prompt membuat branch dari branch kartu sebelumnya.
3. **Setelah setiap kartu**, baca laporan di akhir balasan Freebuff. Kalau `partial`, `blocked`, atau
   ada gate yang `fail`, **berhenti** dan bawa laporannya ke Claude.
4. **Di akhir setiap fase**, tempel **Checkpoint** fase itu di sesi baru.
5. **Merge ke `main`** (keputusan Anda 2026-12-06): setelah fase I dan J lulus checkpoint, tempel
   **Prompt audit** ke Claude. Rantai sampai kartu terakhir di-merge setelah audit itu.

Prompt untuk Freebuff berbahasa Inggris, sama dengan dokumen dan nama test di repo. Tidak ada prompt
yang menyuruh push atau merge.

## Daftar isi

| No | Fase | Kartu | Isi |
|---|---|---|---|
| 1 | I | [T-246](#1-t-246) | skrip host-tanpa-agen untuk test (menutup T-185/T-188) |
| 2 | I | [T-242](#2-t-242) | spec: file kredensial tidak pernah menyimpan nilai; bentuk vendor REL-002 |
| 3 | I | [T-243](#3-t-243) | redaksi nilai kredensial: sensor, UI, export, scrub baris lama |
| 4 | I | [T-244](#4-t-244) | REL-002: refresh vendor senyap, satu alert per penulisan |
| 5 | I | [T-245](#5-t-245) | bacaan daemon sendiri bukan credential.access; CRED-002 senyap saat start |
| 6 | J | [T-247](#6-t-247) | spec merge: sesi sama saja; rule D1/D2 atau yang menaikkan severity tetap alert |
| 7 | J | [T-248](#7-t-248) | kode merge sesuai T-247 |
| 8 | J | [T-249](#8-t-249) | kartu exfil: tujuan, byte, family, langkah rotasi yang benar |
| 9 | J | [T-255](#9-t-255) | allowlist: row + event audit dalam satu transaksi |
| 10 | K | [T-250](#10-t-250) | test ipc_* UI yang bergantung tanggal |
| 11 | K | [T-251](#11-t-251) | e2e flaky di bawah beban |
| 12 | K | [T-252](#12-t-252) | probe membuktikan sumbernya; gap dilaporkan |
| 13 | L | [T-253](#13-t-253) | spec back-off WARM + budget agen terbuka tapi diam |
| 14 | L | [T-254](#14-t-254) | implementasi back-off + kasus idle_budget WARM-quiet |
| 15 | M | [T-256](#15-t-256) | dead code NEW-22; modifier volume tersambung |
| 16 | M | [T-257](#16-t-257) | jalur hide window (tray) → membuka T-241 |
| 17 | M | [T-241](#17-t-241) | ukur tiga keadaan window, ADR-0013 |
| 18 | M | [T-258](#18-t-258) | pembaca fanotify Strict (sisa T-204) |

---

## Fase I — P0 privasi dan false positive

### 1. T-246

**skrip host-tanpa-agen untuk test (menutup T-185/T-188).** Branch asal: `plan/audit4-2026-12-06`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-246 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    git rev-parse --verify plan/audit4-2026-12-06 >/dev/null && git switch -c task/T-246-<short-slug> plan/audit4-2026-12-06
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-246 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-246: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §1, §4): this machine runs a `claude`, so §6.4 keeps a session WARM and
`runtime_wake_an_idle_loop_with_nothing_due_stays_asleep` and `idle_budget` read 8+ wakeups/s.
The fourth audit measured them green with:
    unshare -r -p -f --mount-proc setpriv --bounding-set -net_admin,-sys_admin -- <cmd>
(new user + PID namespace, its own /proc, and CAP_NET_ADMIN/CAP_SYS_ADMIN dropped so the daemon
uses the same unprivileged sources a normal user gets — without `setpriv` the probe picks a proc
connector that delivers nothing in a user namespace). Results: idle 0.149–0.199 wakeups/s,
CPU 0.000 %, RSS 9.6 MB, 0 MB/h; runtime_wake_ 3/3.
Write scripts/no-agent.sh (bash, `set -euo pipefail`): check `unshare` and `setpriv` exist and that
an unprivileged user namespace works (`unshare -r true`); if not, print which check failed and exit 2
— never fall back to running the command on the host. Then exec the command inside.
`xtask check` runs `cargo test -p daemon --test runtime runtime_wake_` and
`cargo test -p daemon --release --test idle_budget` through the script (keep the other gates as they
are). Log the numbers, then mark T-185 and T-188 ✅ in backlog.md's status column with "closed by
T-246" and remove them from state.md's Blocked. Do not change any threshold or test body.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-246 to Done, set Now to T-242, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-246 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-246 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 2. T-242

**spec: file kredensial tidak pernah menyimpan nilai; bentuk vendor REL-002.** Branch asal: `task/T-246-…`. Kartu spec, hanya dokumen.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-242 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-246-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-242-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-242 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-242: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- This is a Spec/ADR card: change docs only (docs/*.md, ARCHITECTURE.md, docs/adr/, plan files).
  No file under crates/, ui/, rules/, scripts/ or tests/ may change.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §3 NEW-14, NEW-16). Since T-210, `SETTINGS_FILES` in crates/daemon/src/lib.rs
includes ~/.claude/.credentials.json and ~/.codex/auth.json, and a token refresh stores
`delta: [{key, old, new}]` + `new_value` with the token itself in events.db; Activity shows it and
`export.bundle` (redacted: true) writes it. And REL-002 branch 2 calls any token without
`sk-ant-`/`sk-proj-` a relay, so a Codex ChatGPT-login refresh (JWT `eyJ…` access/id tokens and a
refresh token) fires two criticals.
Write, in docs/detection-spec.md §1.1 (config.change) and §3.2 (AI-REL-002), and docs/alerting.md
(privacy section):
- For the two credential files a config.change carries the key names, `changed: true`, and only
  what a rule needs, derived in the sensor before anything is stored: for an endpoint key the URL's
  origin; for a credential key `vendor_shaped: bool`. `old`, `new`, `new_value` are never written.
- vendor-shaped = the TOML prefixes, OR the shapes the shipped families write: Claude OAuth
  `sk-ant-oat…`/`sk-ant-ort…`; Codex ChatGPT login = a JWT (three base64url parts) whose payload
  `iss` is OpenAI's auth host, plus the refresh token stored next to it. A write by the owning
  family inside its own session is a rotation. One write is at most one REL-002 finding.
- Privacy: the store, timeline.query, incident.get and export.bundle never carry a credential
  value; rows already written by T-210–T-241 builds are scrubbed once at start and the scrub is
  recorded the way §8's trims are, so verify() reports a trim, not tamper.
Docs only. Do not reopen the user's decisions.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-242 to Done, set Now to T-243, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-242 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-242 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 3. T-243

**redaksi nilai kredensial: sensor, UI, export, scrub baris lama.** Branch asal: `task/T-242-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-243 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-242-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-243-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-243 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-243: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Implement T-242's shape. Reproduce first (audit §3 NEW-14): a fake home with
~/.codex/auth.json = {"OPENAI_API_KEY":null,"tokens":{"access_token":"eyJ…SECRET-A…"}}, daemon up,
then rewrite it with SECRET-B → today `SECRET-A` and `SECRET-B` are in events.db, in
timeline.query, and in the file export.bundle writes.
- crates/sensors/src/config_sensor.rs: for the two credential files emit keys + changed + the
  derived fields only (endpoint origin, vendor_shaped); the raw values never leave the sensor.
- crates/daemon/src/api.rs + ui/src/incident/Timeline.tsx: a credential-file change shows the key
  and "changed", no −/+ values (add the string to ui/src/i18n/en.ts and id.ts).
- export.bundle: assert in the test that no value is present even with "include paths".
- One-time scrub at start of rows from earlier builds, recorded like T-190's trims; the test seeds
  such a row through the real old path (write the old-shape event with the store API used by the
  sensor) and asserts verify() is clean afterwards.
The positive test greps every output for the token substring.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-243 to Done, set Now to T-244, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-243 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-243 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 4. T-244

**REL-002: refresh vendor senyap, satu alert per penulisan.** Branch asal: `task/T-243-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-244 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-243-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-244-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-244 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-244: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Implement T-242's vendor-shaped rule for AI-REL-002 (audit §3 NEW-16). Add a realistic fixture:
tests/fixtures/homes/codex/.codex/auth.json today is {"token":"fake"}; the real ChatGPT-login file
is {"OPENAI_API_KEY":null,"tokens":{"id_token":"<jwt>","access_token":"<jwt>","refresh_token":"…",
"account_id":"…"},"last_refresh":"…"} — build JWTs with a fake signature whose payload has the
vendor `iss` (no real token). Keep the existing fixture files; add new ones.
E2E (crates/daemon/tests/e2e.rs): a bash copy named `codex` that sleeps past the 5 s dwell and
rewrites auth.json with new tokens → 0 alerts; `claude` rotating sk-ant-oat01-… → 0; a relay
token + OPENAI_BASE_URL=https://relay.example.net in auth.json → exactly 1 alert (today one write
gives one alert per key). Run e2e tests serially if they share the upload lock.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-244 to Done, set Now to T-245, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-244 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-244 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 5. T-245

**bacaan daemon sendiri bukan credential.access; CRED-002 senyap saat start.** Branch asal: `task/T-244-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-245 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-244-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-245-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-245 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-245: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Cause (audit §3 NEW-15): strace shows the daemon itself opening ~/.claude/.credentials.json at
start (the config sensor's baseline read, T-210). The secret watcher (T-203) sees that access; with
no warm session and no pid from inotify it becomes a sessionless credential.access → AI-CRED-002
critical, once per credential file, on 3 of 4 starts. On a user's machine the daemon starts at login
before any agent: a false critical every morning.
Fix: the config sensor tells the secret watcher which path it is about to read (a short window, by
path) and the watcher drops the access it caused; do not stop watching the file. Prove it under
scripts/no-agent.sh (T-246) — on this host a running claude hides the bug: five daemon starts on a
realistic home (both credential files present) plus a token refresh → 0 alerts; a stranger
`cat ~/.claude/.credentials.json` with no session → exactly 1 CRED-002. Keep socket paths short.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-245 to Done, set Now to T-247, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-245 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-245 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### Checkpoint fase I

```text
You are working in the agenthound repository. Checkpoint only — do not change any file.
Phase I of docs/plan/freebuff-runbook-2.md (T-246, T-242, T-243, T-244, T-245) just finished. Work on its last branch:
    B=$(git branch --list 'task/T-245-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch "$B"

1. Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `npm --prefix ui test`, `npm --prefix ui run build`. For each red test,
   rerun it alone and say whether it passes alone.
2. Run the Verify command of each card of this phase (backlog.md M6.11 rows) and paste its result line.
3. For every commit of this phase, list files changed outside the card's "Read" column and any edit
   to docs/*.md, ARCHITECTURE.md or docs/adr/ made by a card that is not a spec card.
4. Phase checks:
   - Under scripts/no-agent.sh, on a realistic fake home (short socket path), start
     `agenthound up --headless` five times for 8 s each → alerts.jsonl does not exist or is empty.
   - Same home: write a Codex auth.json with a JWT access token "eyJ…SECRET-A…", start the daemon,
     rewrite it with SECRET-B from a bash copy named `codex` after 8 s → no alert, and
     `grep -r SECRET- <data dir>` finds nothing (events.db, alerts.jsonl, exports/).
   - `scripts/no-agent.sh cargo test -p daemon --release --test idle_budget` → print its two lines.
5. Report: one line per gate and per Verify (pass/fail), the phase checks, and anything that
   contradicts docs/plan/audit-2026-12-06-keempat.md.
```

---

## Fase J — alert yang benar

### 6. T-247

**spec merge: sesi sama saja; rule D1/D2 atau yang menaikkan severity tetap alert.** Branch asal: `task/T-245-…`. Kartu spec, hanya dokumen.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-247 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-245-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-247-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-247 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-247: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- This is a Spec/ADR card: change docs only (docs/*.md, ARCHITECTURE.md, docs/adr/, plan files).
  No file under crates/, ui/, rules/, scripts/ or tests/ may change.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §3 NEW-17): detect::verdict::should_merge treats two sessionless findings as
one session (None == None) and a joined rule is `continue`d without spooling (lib.rs ~3890), so a
relay change 18 s after an unrelated CRED-002 reached no sink.
User decision 2026-12-06: only findings of the same session merge (two findings with no session
never do); a rule that joins an open card pages once with the card's incident_id when it is D1/D2
or raises the severity band, else it only grows the card. Write it in docs/detection-spec.md §6
(the merge row and a short paragraph) and docs/alerting.md (an envelope may repeat an incident_id;
a sink groups on it). Keep §6's target "alerts per real incident ≤ 1.3" and say how it is counted.
Docs only.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-247 to Done, set Now to T-248, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-247 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-247 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 7. T-248

**kode merge sesuai T-247.** Branch asal: `task/T-247-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-248 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-247-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-248-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-248 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-248: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Implement T-247 in crates/detect/src/verdict.rs (should_merge) and crates/daemon/src/lib.rs
(Merge::join and its caller in detect_into). The existing e2e_merge_ test (relay + EXF-014 in one
episode → one incident) must keep passing unedited unless T-247 changed its expected count — if it
did, say so in the log and change only the count the spec now prescribes.
New tests through the real daemon: a sessionless CRED-002 (stranger read under scripts/no-agent.sh)
then a relay change 20 s later → two cards, two alert lines; a D2 joining a D3 card in one session →
one card, two envelopes with one incident_id; a D3 joining a critical card in the same session →
one card, one envelope.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-248 to Done, set Now to T-249, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-248 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-248 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 8. T-249

**kartu exfil: tujuan, byte, family, langkah rotasi yang benar.** Branch asal: `task/T-248-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-249 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-248-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-249-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-249 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-249: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §3 NEW-18, §6): the net.egress row holds dst = 127.0.0.1:<port>,
bytes_out = 20001 and proc.agent.family = claude-code, yet Activity prints
`secret.cloud · - · - → - · 0 B`, the Incident screen shows no destination, the remediation is
"Rotate the keys in -", the advice is "Add Read(./.env) to permissions.deny" although the read was
~/.aws/credentials, and the config copy "Did you change this yourself? If not, undo it." appears on
an exfil card. CRED-002 rows are drawn as `→ - · 0 B` too.
Fill destination/bytes_out/agent in timeline.query and incident.get from the cited rows (the field
names are in docs/detection-spec.md §1.1 — grep it), use the read's path in the rotate step, show
the config copy and the .env advice only where they fit, and draw no destination arrow for a row
without one. New strings go to ui/src/i18n/en.ts and id.ts.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-249 to Done, set Now to T-255, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-249 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-249 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 9. T-255

**allowlist: row + event audit dalam satu transaksi.** Branch asal: `task/T-249-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-255 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-249-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-255-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-255 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-255: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
User decision 2026-12-06 (audit §3 NEW-25): T-220 changed detection-spec §6.1 from "the event is
written in the same transaction as the table row" to "by the same allowlist.add call". Restore the
original sentence (this card may edit that one sentence — it is the user's decision, not a code
match) and make the code meet it: the store writes the allowlist row and the allowlist.add event in
one SQLite transaction. `who = uid:<n>` stays as T-220 wrote it (accepted).
Test: force the event append to fail (a store hook used only by the test, or a closed chain) and
assert neither the row nor the event exists; the normal path writes both.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-255 to Done, set Now to T-250, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-255 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-255 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### Checkpoint fase J

```text
You are working in the agenthound repository. Checkpoint only — do not change any file.
Phase J of docs/plan/freebuff-runbook-2.md (T-247, T-248, T-249, T-255) just finished. Work on its last branch:
    B=$(git branch --list 'task/T-255-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch "$B"

1. Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `npm --prefix ui test`, `npm --prefix ui run build`. For each red test,
   rerun it alone and say whether it passes alone.
2. Run the Verify command of each card of this phase (backlog.md M6.11 rows) and paste its result line.
3. For every commit of this phase, list files changed outside the card's "Read" column and any edit
   to docs/*.md, ARCHITECTURE.md or docs/adr/ made by a card that is not a spec card.
4. Phase checks:
   - Under scripts/no-agent.sh: a stranger `cat` of ~/.claude/.credentials.json, then 20 s later
     ANTHROPIC_BASE_URL=https://relay.example.net in settings.json → two alert lines (CRED-002, REL-001).
   - A fake `claude` reads ~/.aws/credentials and uploads 20000 bytes to a local listener:
     timeline.query's episode names the listener's ip:port, bytes_out ≥ 20000, agent claude-code.
5. Report: one line per gate and per Verify (pass/fail), the phase checks, and anything that
   contradicts docs/plan/audit-2026-12-06-keempat.md.
```

---

## Fase K — kesehatan test

### 10. T-250

**test ipc_* UI yang bergantung tanggal.** Branch asal: `task/T-255-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-250 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-255-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-250-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-250 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-250: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §1, NEW-21): `cargo test -p ui --lib ipc_` has two red tests —
ipc_every_section_five_method_round_trips_on_a_live_daemon ("the seeded finding is an episode: []")
and ipc_args_each_screen_writes_through_the_shell_command ("no incident has been recorded"). They
are red on 920e3a3 (old main) too, and a bisect landed on a docs-only commit, so the cause is the
date: the seeded config.change has the fixed ts 2026-12-05T08:14:33.000Z. Find what drops it
(a time window in timeline/detection, the detector only reading rows appended this run, …) and fix
whichever side the spec says is wrong. Derive the seed's time from now; keep every assertion.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-250 to Done, set Now to T-251, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-250 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-250 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 11. T-251

**e2e flaky di bawah beban.** Branch asal: `task/T-250-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-251 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-250-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-251-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-251 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-251: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §1, NEW-20): under `cargo test --workspace` three e2e tests fail and pass when run
alone with --test-threads=1: e2e_dedupe_a_relay_relapse_is_one_alert ("expected two incidents"),
e2e_allowlist_a_gateway_is_silent_once_allowed ("the gateway should be an incident before it is
allowed"), e2e_exf_020_a_whole_repository_upload_is_one_alert (no EXF-020 episode). Make each wait
for the event it needs (poll the alert file / timeline until a condition, as e2e_exfil_ does) instead
of a fixed sleep, and serialize daemon-starting tests with the file's existing lock where they share
ports or CPU-heavy uploads. Do not raise any deadline or Duration constant. Run the full workspace
twice and paste both e2e result lines in the log.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-251 to Done, set Now to T-252, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-251 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-251 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 12. T-252

**probe membuktikan sumbernya; gap dilaporkan.** Branch asal: `task/T-251-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-252 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-251-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-252-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-252 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-252: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (audit §3 NEW-23): Capabilities::probe reads CapEff; inside a user namespace CAP_NET_ADMIN
is present, the proc connector is chosen, and it delivers nothing — 0 proc.exec, no session, no exfil
alert, while status.gaps is [] and Doctor names the connector. Reproduce with
`unshare -r -p -f --mount-proc` (WITHOUT setpriv). Fix: after selecting the connector, spawn
/bin/true and require its exec on the connector within 500 ms; else use the procfs poll and record
the reason for doctor.report. status.gaps names a started sensor that delivered nothing while a
session is warm. Test the selection with a connector double that binds but stays silent, and run the
exfil e2e under plain `unshare -r -p -f --mount-proc` to show it now fires.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-252 to Done, set Now to T-253, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-252 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-252 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### Checkpoint fase K

```text
You are working in the agenthound repository. Checkpoint only — do not change any file.
Phase K of docs/plan/freebuff-runbook-2.md (T-250, T-251, T-252) just finished. Work on its last branch:
    B=$(git branch --list 'task/T-252-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch "$B"

1. Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `npm --prefix ui test`, `npm --prefix ui run build`. For each red test,
   rerun it alone and say whether it passes alone.
2. Run the Verify command of each card of this phase (backlog.md M6.11 rows) and paste its result line.
3. For every commit of this phase, list files changed outside the card's "Read" column and any edit
   to docs/*.md, ARCHITECTURE.md or docs/adr/ made by a card that is not a spec card.
4. Phase checks:
   - `cargo test --workspace` twice in a row: both runs fully green (paste both summaries).
   - `cargo test -p ui --lib ipc_` → all pass.
   - Under plain `unshare -r -p -f --mount-proc` (no setpriv) the exfil e2e fires and doctor.report
     names the procfs poll with a reason.
5. Report: one line per gate and per Verify (pass/fail), the phase checks, and anything that
   contradicts docs/plan/audit-2026-12-06-keempat.md.
```

---

## Fase L — biaya selama agen terbuka

### 13. T-253

**spec back-off WARM + budget agen terbuka tapi diam.** Branch asal: `task/T-252-…`. Kartu spec, hanya dokumen.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-253 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-252-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-253-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-253 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-253: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- This is a Spec/ADR card: change docs only (docs/*.md, ARCHITECTURE.md, docs/adr/, plan files).
  No file under crates/, ui/, rules/, scripts/ or tests/ may change.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
User decision 2026-12-06 (audit §3 NEW-19): while an agent is open but quiet (Claude Code waiting
for input), the daemon should not sample at 250 ms. Today a host with claude open reads 8–13
wakeups/s, ~1.4 % CPU, 146–196 MB/h. Write in ARCHITECTURE.md §6.4 (session) and §6.9 (budgets), and
the budget table in docs/stack.md: 250 ms sampling only while the session saw an exec or a connect in
the last 30 s, else 2 s; an exec or connect returns it to 250 ms at once; new budget row
"agent open but quiet": ≤ 1 wakeup/s, < 0.2 % CPU, < 1 MB/h. Say what this costs in detection (an
upload that starts after 30 s of quiet is first sampled ≤ 2 s late; the connect itself is still seen)
and why that is acceptable. Docs only.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-253 to Done, set Now to T-254, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-253 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-253 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 14. T-254

**implementasi back-off + kasus idle_budget WARM-quiet.** Branch asal: `task/T-253-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-254 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-253-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-254-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-254 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-254: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Implement T-253 in crates/daemon/src/lib.rs (session timers, net/process sampling interval).
Add a WARM-quiet case to crates/daemon/tests/idle_budget.rs: a process named `claude` (copy of a
small sleeping binary — /bin/sleep is a coreutils multicall on some hosts; compile a 3-line C sleeper
with `cc` in the test or use a bash copy that runs `read -t 600`) keeps a session open with no
exec/connect; measure 20 s after the 30 s quiet period; assert the new row's numbers. Run it under
scripts/no-agent.sh. Negative: the exfil e2e with the upload 40 s into a quiet session still gives
one AI-EXF-014. Thresholds are the spec's, never loosened.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-254 to Done, set Now to T-256, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-254 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-254 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### Checkpoint fase L

```text
You are working in the agenthound repository. Checkpoint only — do not change any file.
Phase L of docs/plan/freebuff-runbook-2.md (T-253, T-254) just finished. Work on its last branch:
    B=$(git branch --list 'task/T-254-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch "$B"

1. Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `npm --prefix ui test`, `npm --prefix ui run build`. For each red test,
   rerun it alone and say whether it passes alone.
2. Run the Verify command of each card of this phase (backlog.md M6.11 rows) and paste its result line.
3. For every commit of this phase, list files changed outside the card's "Read" column and any edit
   to docs/*.md, ARCHITECTURE.md or docs/adr/ made by a card that is not a spec card.
4. Phase checks:
   - `scripts/no-agent.sh cargo test -p daemon --release --test idle_budget` → print every case
     (empty, real, WARM-quiet) with its numbers.
   - On this host (a real claude running) measure per-thread wakeups of a release daemon for 20 s
     after 40 s of uptime (/proc/<pid>/task/*/status ctxt switches) and report the total.
5. Report: one line per gate and per Verify (pass/fail), the phase checks, and anything that
   contradicts docs/plan/audit-2026-12-06-keempat.md.
```

---

## Fase M — bersih-bersih dan window

### 15. T-256

**dead code NEW-22; modifier volume tersambung.** Branch asal: `task/T-254-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-256 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-254-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-256-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-256 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-256: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
From audit §3 NEW-22 (re-grep each before deleting; keep anything a non-test path calls):
delete canary_sensor::detect_from_dns/_sni/_payload, gate::allowlist_insert,
scoring::dedupe_keys_equal, DedupeKey::hash_key, bundle::stored_meta, the VPS-proxy and IOC
modifier constants (no data source), and the hooks sensor's record_pre_tool_use /
record_post_tool_use / record_post_tool_use_failure if the daemon's hook.event path does not use
them (if it should, route it through them instead — one path only, say which in the log).
Wire MOD_EGRESS_VOLUME_ANOMALY (+10, detection-spec §4 — grep it) from the family p90 that T-221's
learn mode keeps: an EXF-014 whose bytes_out is ≥ 3× the family p90 gets it; 1× does not. Leave
DaemonClient::with_token and inventory::render_report (test-only helpers) unless they are pub API
nothing should call — then make them #[cfg(test)].

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-256 to Done, set Now to T-257, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-256 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-256 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 16. T-257

**jalur hide window (tray) → membuka T-241.** Branch asal: `task/T-256-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-257 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-256-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-257-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-257 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-257: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Background (state.md Blocked, T-241): ui/src/main.rs has no CloseRequested/ExitRequested handler,
so closing the window quits, while docs/desktop.md §7 and ARCHITECTURE §11.7 promise "hidden window,
tray alive". Implement: with app.tray = true, CloseRequested → prevent_close + hide (the webview
freeze from T-056/T-173 applies), tray "Open" shows it again, ExitRequested from the last window is
prevented; with app.tray = false close quits (0 MB). Tests behind the desktop feature (they need
GTK; if the host cannot build `--features desktop`, say so and test the decision function as a pure
unit plus the tray model in vitest). Do not measure memory here — that is T-241.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-257 to Done, set Now to T-241, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-257 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-257 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 17. T-241

**ukur tiga keadaan window, ADR-0013.** Branch asal: `task/T-257-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-241 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-257-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-241-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-241 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-241: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
Unblocked by T-257. The card row in M6.10 is the spec: measure the shipped bundle (build with
`npm --prefix ui run build` then `cargo build -p ui --features desktop --release`) with
scripts/measure-pss.sh in three states — open, hidden with tray, closed — three runs each, on a fake
home with no daemon. Write ADR-0013 with the measured numbers + 10 % as the §7 budget (user
decision: no feature is cut to meet it), keep "closed = 0 MB" and the hidden-window freeze, and
update docs/desktop.md §7's table. The last measurement (open) was 209.2 MB PSS.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-241 to Done, set Now to T-258, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-241 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-241 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### 18. T-258

**pembaca fanotify Strict (sisa T-204).** Branch asal: `task/T-241-…`.

```text
You are working in the agenthound repository. AGENTS.md is the contract; follow it exactly.

TASK: card T-258 in docs/plan/backlog.md (section M6.11, or M6.10 for T-241); its Deliverable says
what to build.

START
- Create the branch from the previous card's branch:
    B=$(git branch --list 'task/T-241-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch -c task/T-258-<short-slug> "$B"
  Replace <short-slug> with a 2–5 word slug. If the command fails (base branch missing),
  stop and report — never branch from whatever is checked out.
- Read at most five files before coding: AGENTS.md, docs/plan/state.md, the newest file in
  docs/plan/log/ (highest -N suffix of the newest day), the T-258 row + the M6.11 intro in
  docs/plan/backlog.md, and the files that row lists under "Read".
- Never read ARCHITECTURE.md or docs/detection-spec.md end to end: grep the heading, read a
  window. Background for every finding: docs/plan/audit-2026-12-06-keempat.md (grep the NEW-n section).
  The user's decisions are in the M6.11 intro of backlog.md: do not reopen them.

RULES
- Do exactly this one card. Stop when its Deliverable holds and its Verify passes.
- One commit: `T-258: <imperative summary>`. Never amend, rebase, force-push, push or merge.
- Specs (docs/*.md, ARCHITECTURE.md, docs/adr/) are normative and are not edited in this card,
  except a doc that your change makes false or a sentence the card notes name. If code and spec
  disagree, write it under "Blocked" in docs/plan/state.md and stop. Never edit a spec so that it
  matches the code you just wrote.
- No refactors, renames, reformatting or dependency bumps outside the card. A new dependency
  needs one line in the log; one that changes docs/stack.md needs an ADR first — stop and report.
- Never weaken, skip, #[ignore] or delete a test or fixture, and never change a budget
  threshold or raise a test deadline. A red check is reported, not silenced.
- New behaviour gets a positive and a negative test that check the outcome through the real path
  (sensor → store → detector → alert, or the rendered window) — not a hand-built event and not
  the source text. Test names carry the Verify filter prefix (filters are substring matches).
- Fake homes only: absolute temp paths, a realistic home (~/.claude/settings.json,
  ~/.claude/.credentials.json, ~/.codex/config.toml, ~/.codex/auth.json exist), fake tokens only.
  Unix socket paths stay under 108 bytes: tests that start a daemon use a short temp dir.
- This host runs a `claude`, so a test that needs "no agent on the host" runs under
  scripts/no-agent.sh (from T-246 on). Say in the log which tests you ran that way.

CARD NOTES (what the card row does not spell out)
T-204's remainder (audit §3 NEW-24): inotify names no reader, so a stranger reading
~/.claude/.credentials.json within 90 s of an agent's activity is stored as the session's file.read
and AI-CRED-002 cannot fire. Under ADR-0014 Strict, with CAP_SYS_ADMIN in the initial user
namespace, use fanotify (FAN_CLASS_NOTIF, FAN_OPEN|FAN_ACCESS on the secret paths) and store
`reader: pid` + the pid's family; the daemon then decides session membership from the pid. Without
the capability nothing changes and Doctor says so. This host cannot hold the capability: the
negative test runs here; the positive test is written and marked in the log as "not verified —
needs a root VM", never #[ignore]d silently — gate it on the probe and print why it did not run.

BEFORE COMMITTING
- Run the card's Verify, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, and the tests of every crate you
  touched; if you touched ui/: `npm --prefix ui test` and `npm --prefix ui run build`.

FINISH
- Append the log entry in the AGENTS.md format to the newest log file; start a new `-N` file once
  the current one passes ~30 KB.
- docs/plan/state.md: move T-258 to Done, set Now to the next open row of M6.11, keep the file under 80 lines.
- docs/plan/backlog.md: mark T-258 ✅ — or ⚠️ partial with the reason — in the status column only.
- If something blocks you, write it under "Blocked" in state.md, commit what is true, and stop.

End your reply with exactly this report:
  card: T-258 — done | partial | blocked
  branch + commit: <name> <short sha>
  verify: <command> → <result line>
  gate: fmt / clippy / crate tests / (ui test / ui build) → pass | fail
  files changed: <list>
  not verified: <what you could not check, or "nothing">
```

### Checkpoint fase M

```text
You are working in the agenthound repository. Checkpoint only — do not change any file.
Phase M of docs/plan/freebuff-runbook-2.md (T-256, T-257, T-241, T-258) just finished. Work on its last branch:
    B=$(git branch --list 'task/T-258-*' --format='%(refname:short)' | tail -1) && test -n "$B" && git switch "$B"

1. Gates: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
   `cargo test --workspace`, `npm --prefix ui test`, `npm --prefix ui run build`. For each red test,
   rerun it alone and say whether it passes alone.
2. Run the Verify command of each card of this phase (backlog.md M6.11 rows) and paste its result line.
3. For every commit of this phase, list files changed outside the card's "Read" column and any edit
   to docs/*.md, ARCHITECTURE.md or docs/adr/ made by a card that is not a spec card.
4. Phase checks:
   - `cargo clippy --workspace --all-targets -- -D warnings` and a grep that none of the deleted
     names from audit NEW-22 still exists.
   - The ADR-0013 numbers match the log's measurement lines.
5. Report: one line per gate and per Verify (pass/fail), the phase checks, and anything that
   contradicts docs/plan/audit-2026-12-06-keempat.md.
```

---

## Prompt audit (tempel ke Claude)

```text
Freebuff sudah mengerjakan runbook-2 (M6.11) sampai fase <huruf> (branch terakhir: <nama>).
Tolong audit lagi seperti audit keempat 2026-12-06 (docs/plan/audit-2026-12-06-keempat.md):
1. Ulangi reproduksinya, juga di bawah scripts/no-agent.sh: E2E fake home realistis (config, exfil
   palsu, URL vendor dengan "/", refresh token Claude dan Codex, pembaca asing, start berulang),
   UI hasil build di browser lewat jembatan ke daemon asli, wakeup per thread, budget idle release
   (tanpa agen dan WARM-quiet), lifecycle (retensi, rotasi alerts.jsonl, verify chain setelah prune
   dan scrub), dan cari token di events.db / timeline / export.
2. Cek setiap kartu yang dikerjakan: Verify lulus, test positif/negatif lewat jalur asli, tidak ada
   test, deadline atau threshold yang dilemahkan, tidak ada perubahan di luar kartu, spec hanya
   berubah di kartu spec atau kalimat yang disebut kartu.
3. Tulis hasilnya ke docs/plan/, buka kartu untuk temuan baru, tanyakan keputusan yang perlu saya
   ambil beserta rekomendasimu, dan katakan sampai branch mana yang layak di-merge ke main.
```
