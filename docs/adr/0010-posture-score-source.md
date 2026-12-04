# ADR-0010 — where `status.get`'s `posture` comes from

- **Status:** accepted (2026-12-04) — option 1
- **Unblocks:** T-137
- **Related:** `docs/inventory.md` §4/§7, `docs/desktop.md` §3, `crates/core/src/ipc/mod.rs`

## Context

`Status` carries `posture: String` and `docs/desktop.md` §3 lists "verdict, posture, sensor
health, gap markers" as what `status.get` answers. T-137 asks the run loop to report "the
inventory's score and band" there, and `unknown` (not an empty string) for a home that was never
scanned.

Two things the card assumes do not exist:

- **There is no score.** `docs/inventory.md` §7 defines a per-agent 0–100 number from nine
  weighted checks (shell access, YOLO flag, sandbox, deny rule, credential file mode, endpoint
  allowlist, version age, MCP servers, shared key) with bands 0–20 `ok`, 21–45 `review`, 46–70
  `risky`, 71+ `critical`. No crate computes it, and `grep posture` finds only the `String`
  field and the UI type.
- **The scan cannot feed it.** `inventory::scan::Install` is `family`, `path`, `scope`, `status`,
  `confidence`, `binary`, `fingerprint`. None of §7's inputs are collected; `auth_kinds` is a
  signature field (`docs/inventory.md` §4) "used by the posture score" but no code reads it, and
  sandbox/YOLO flags, deny rules, credential modes and the endpoint allowlist would each need a
  config read that does not exist for the inventory side.

A single `String` also has no defined content: §7's score is per agent, while the daemon answers
for the machine.

## Options

**Option 1 — a real score, computed where its inputs are.** Add `inventory::posture` taking
per-agent `PostureInputs` (config flags, credential mode, endpoint allowlist, version age, MCP
count, auth kinds), collected by a small config read; `Status.posture` becomes the worst agent's
band and score in one documented form (for example `"risky 52"`), `unknown` when no scan exists.
Costs an M/L card plus the input collector, and fixes §7's unanswered cases (what an unknown
check scores, whether the worst agent is the right summary).

**Option 2 — a coarse score from the registry counts.** `inventory::registry::Registry` already
counts families, shell-capable entries, credentialed entries, MCP servers and unapproved
installs. A score over those counts is cheap but is not §7: it would need §7 rewritten to match,
which is a spec change, not an implementation.

**Option 3 — leave `posture` empty and render it from the inventory surface.** No new semantics,
but `status.get` keeps answering an empty string and T-137 stays unfulfilled.

## Decision

**Option 1**, accepted 2026-12-04: the score is computed where its inputs are. The three open
questions are answered here and are normative for T-137 and every later posture surface.

### 1. One string, one agent, one rendering

`posture` describes the **single worst agent**: highest band, then the higher score within that
band, then the lexicographically smaller family name so the answer is stable between runs. The
string is `"<band> <score>"` — the lower-case band from §7's table, a space, the integer: `"risky
52"`, `"critical 85"`, `"ok 0"`. A scanned home with no agents is `"ok 0"`. A home that has never
been scanned is the literal `"unknown"`, never an empty string.

### 2. An unread check contributes nothing

A check whose input was not read (no config file, no permission, no allowlist to read) contributes
**0** and is skipped; unknown is not scored as a `review`-level finding. The weights are additive
evidence capped at 100 — they sum to 125, so not every check can fire — and inventing a finding
would report risk nobody observed and would make an unreadable file look like a posture change.
The band therefore describes **observed** risk and is a floor, which §7 now says in one sentence.

### 3. The daemon reads a persisted report, never scans at start

Neither of the two obvious sources works as-is:

- `scan_cold(home)` walks the home; calling it from the daemon's start would scan a home nobody
  asked about and put filesystem latency on `status.get`.
- Today's checkpoint row cannot answer either: `ScanState` holds `last_cold`, path sets and
  fingerprints but **no installs and no families**, so no per-agent score is derivable from it.

So the scan persists its **report** — the `Install` list plus the per-agent posture inputs — next
to the existing state (written by `persist_state` into the same per-home checkpoint store). The
daemon loads that report read-only, scores it with `inventory::posture`, and answers `"unknown"`
when no report exists. "Never scanned" is a real, cheap state, and the number the daemon prints is
the number the inventory page shows.

## Consequences

- T-137 is unblocked: it adds `inventory::posture`, persists the report, and reports the worst
  agent's band+score (or `unknown`) from `status.get`.
- The daemon gains a dependency on `inventory` but reads only stored data.
- §7's config-side inputs now have a collector (T-142): `inventory::posture::collect` reads Claude
  Code's `settings.json` and `~/.claude.json` (MCP servers), Codex's `config.toml`, and the
  signature's credential file for mode and sharing, so a real scan no longer reports `"ok 0"`. The
  remaining families, `shell_access` and `old_version` still contribute 0 under decision 2.
