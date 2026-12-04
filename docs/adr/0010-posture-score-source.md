# ADR-0010 — where `status.get`'s `posture` comes from

- **Status:** proposed (2026-12-04)
- **Blocks:** T-137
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

Proposed: **option 1**, because it is the only one that reports what §7 already promises, and it
keeps the score next to the data it scores. It needs three answers before a card can implement it,
and this ADR is where they belong:

1. Which agent a machine-wide `posture` string describes — the worst band (ties broken by score),
   and its exact rendering.
2. What a check whose input is unavailable contributes (skip its weight, or treat it as a
   `review`-level finding?), so two machines with the same agents cannot score differently by
   accident.
3. Where the daemon reads a completed scan: a fresh `inventory::scan_cold` at start (cost, and a
   start that scans a home nobody asked about) or the persisted scan state/checkpoints under
   `<home>/.inventory_scan_checkpoints.db` (which is also what makes "never scanned" a real state).

## Consequences

- Until it is accepted, `status.get` keeps answering `posture: ""`; T-137 is blocked, not done.
- Accepting option 1 adds a daemon dependency on `inventory` and a config read in the inventory
  path; accepting option 2 requires editing §7 first.
