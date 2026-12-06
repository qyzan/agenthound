# AGENTS.md — working agreement for AI contributors

This repository is built mostly by AI agents, one task at a time, under a hard context
budget. This file is the contract. It is short on purpose; the specs are elsewhere and
you should read only the parts a task names.

## Current state

v0.1.0 release candidate: every card through T-290 is implemented and the workspace gates are
green. The daemon, the CLI and the desktop app run end to end; `agenthound up --headless` runs the
sensors, detector, spool and IPC loop, and the desktop app starts and stops the daemon from its own
window. Live board: [`docs/plan/state.md`](docs/plan/state.md). Open cards:
[`docs/plan/backlog.md`](docs/plan/backlog.md). Next task: the first row of **Now** on the board.

## Read protocol

Read at most five files per turn, in this order:

1. this file;
2. `docs/plan/state.md` — the board, never history;
3. your card's row in `docs/plan/backlog.md` (`git log -1 --format=%B` shows what the last card did);
4. only the files that card lists under **Read**.

Do **not** read `ARCHITECTURE.md` (900+ lines) or `docs/detection-spec.md` end to end.
Grep the section you need and read a window around it:

```bash
rg -n '^## 6\.' ARCHITECTURE.md          # find the heading
sed -n '300,360p' ARCHITECTURE.md        # read only that window
```

## Per-turn rules

- One task per turn, in ID order unless the card says otherwise. Stop when the card's
  **Done when** is satisfied — do not start the next one.
- Do not refactor, rename, or "improve" anything the card does not name. No drive-by
  formatting, no dependency bumps, no doc rewrites.
- Specs are normative. If code and spec disagree, fix the code, or write the
  disagreement under **Blocked** and stop. Never edit a spec to match code in the same
  turn that wrote the code.
- No new dependency without one line in the log naming it and why. A dependency that
  changes a choice in `docs/stack.md` needs an ADR first.
- Never weaken a test, skip a gate, delete a fixture, or mark a failing check as known
  to get green. A red check is reported, not silenced.
- No real secrets, tokens, `.env` contents, or real user paths in code, tests, or
  fixtures. Fake homes only.
- Keep the diff small enough to review in one screen per logical change.

## Definition of done

A card is done when all five hold:

1. `Done when` is true, demonstrated by the card's **Verify** command.
2. New behaviour has a positive fixture and a negative one (rule lifecycle,
   [`docs/detection-spec.md`](docs/detection-spec.md) §8).
3. `cargo fmt --check` and `cargo clippy -- -D warnings` pass on the workspace.
4. Docs that the change invalidates are updated in the same turn — and only those.
5. `docs/plan/state.md` is rewritten (move the card, keep it under ~60 lines) and the
   card changes state in `docs/plan/backlog.md`.

## Commit message

The commit is the record; `log/` and the audits are local working notes and are never
pushed. End the commit body with the one thing a resuming agent needs:

```
T-0xx: imperative summary

Why: one sentence, the reason not the diff.
Verify: `cargo test -p core` — pass.
Next: T-0yy (default) or the blocker.
```

## Commit and branch

- branch `task/T-0xx-short-slug`, one task per branch, one commit per task
  (`T-0xx: imperative summary`), plus a second commit only if the log needs its own.
- Never amend, rebase, force-push, or commit unrelated files.

## Where things are

| Need | File |
|---|---|
| system shape, budgets, failure modes | `ARCHITECTURE.md` (grep the section) |
| event schema, rule DSL, scoring | `docs/detection-spec.md` |
| agent discovery, signatures | `docs/inventory.md` |
| sinks, envelope, privacy | `docs/alerting.md` |
| app screens, settings keys | `docs/desktop.md` |
| languages, crates, tooling, budgets | `docs/stack.md` |
| threats, actors, residual risk | `docs/threat-model.md` |
| why a decision exists | `docs/adr/` |
| what to build next | `docs/plan/backlog.md` |
| what happened | `git log` |

## Forbidden

- Reading the whole docs tree "for context"; the board and the last commit are the context.
- Running the full test suite when the card names one package; time is part of the budget.
- Broad renames, mass reformatting, or "while I was here" changes.
- Inventing new rules, sinks, screens, or config keys that no spec mentions.
- Editing `docs/plan/backlog.md` beyond status markers, unless the card is a planning card.
