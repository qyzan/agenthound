# AGENTS.md — working agreement for AI contributors

This repository is built mostly by AI agents, one task at a time, under a hard context
budget. This file is the contract. It is short on purpose; the specs are elsewhere and
you should read only the parts a task names.

## Current state

Design is complete; every card through M5 is implemented and verified by its own command.
M6.5 (runtime wiring) is closed: `agenthound up --headless` runs the sensors, detector, spool and
IPC loop end to end, the event carries its per-kind fields (T-134), the config sensor appends
`config.change` rows (T-135), a settings write reaches the file sink in under 2 s (T-132), and
the four shipped rules are Rust detectors plus TOML (T-133). Live board:
[`docs/plan/state.md`](docs/plan/state.md).
Task list: [`docs/plan/backlog.md`](docs/plan/backlog.md). Next task: the first row of
**Now** on the board.

## Read protocol

Read at most five files per turn, in this order:

1. this file;
2. `docs/plan/state.md` — the board, never history;
3. the newest file in `docs/plan/log/` — what the last agent did; a day continues in
   `YYYY-MM-DD-2.md`, `-3`, …, so the newest means the highest `-N` suffix;
4. the one task card you are executing;
5. only the files that card lists under **Read**.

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
5. The log entry for today is written.

## Log format

Append to the day's current part: `docs/plan/log/YYYY-MM-DD.md`, and once it passes
~30 KB start `YYYY-MM-DD-2.md` (then `-3`, …) instead of growing the old file. Never
append to an earlier part of the day. Create the file from
[`docs/plan/log/README.md`](docs/plan/log/README.md) if missing. Keep one entry per
task, newest at the bottom, maximum ~25 lines:

```md
## T-0xx — <title> (<status: done|partial|blocked>)
- changed: path/a.rs, path/b.rs
- why: one sentence, the reason not the diff
- verify: `cargo test -p core` → pass
- next: T-0yy (default) or the blocker
- note: only if a future agent would otherwise re-derive it
```

Then update `docs/plan/state.md` (move the card, keep it under 80 lines) and mark the
task in `backlog.md`. Do not paste diffs, logs, or full command output into the log.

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
| languages, crates, tooling | `docs/stack.md` |
| threats, actors, residual risk | `docs/threat-model.md` |
| why a decision exists | `docs/adr/` |
| what to build next | `docs/plan/backlog.md` |
| what happened | `docs/plan/log/` |

## Forbidden

- Reading the whole docs tree "for context"; the board and the latest log are the context.
- Running the full test suite when the card names one package; time is part of the budget.
- Broad renames, mass reformatting, or "while I was here" changes.
- Inventing new rules, sinks, screens, or config keys that no spec mentions.
- Editing `docs/plan/backlog.md` beyond status markers, unless the card is a planning card.
