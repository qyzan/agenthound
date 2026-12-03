# Work plan

Three files, three jobs. Nothing here duplicates the architecture; this is about *how*
the work gets done by agents with a small context window.

| File | Job | Size limit | Mutability |
|---|---|---|---|
| [`state.md`](state.md) | the board: what is happening now | 80 lines | rewritten every task |
| [`backlog.md`](backlog.md) | every task, with inputs and a done test | grows by milestone | edited on planning only |
| [`log/YYYY-MM-DD.md`](log/) | what happened, per day | ~25 lines per task | append-only |

`../AGENTS.md` is the contract that makes an agent read these instead of the whole repo.

## Why per-date logs

A single `PROGRESS.md` grows until reading it costs more than the task. A dated log has
a bounded read cost: **the newest file is always the only one a resuming agent needs**,
because each entry says what changed, why, what verified it, and what is next. Older
dates exist for humans and for blame, not for context.

Rules that keep it bounded:

- newest entry at the bottom of today's file;
- one entry per task, never per command;
- no diffs, no pasted output, no restating the spec;
- if a decision will outlive the day, it goes to an ADR or to `state.md`, not to the log;
- yesterday's log is never edited. Corrections are new entries.

## Task shape

Every task is one agent turn (rarely two) and carries exactly these fields:

| Field | Purpose |
|---|---|
| `ID` | `T-0xx`, stable forever |
| `Size` | `S` (< 30 min), `M` (a turn), `L` (two turns, split before starting) |
| `Depends` | task IDs that must be done first |
| `Deliverable` | the artifact that exists afterwards |
| `Read` | the only files the agent should open |
| `Done when` | observable condition, not "implemented" |
| `Verify` | the one command that proves it |

A card without `Verify` is not ready to start. If an agent cannot satisfy `Verify`
without reading a sixth file, the card is too big — split it in the log.

## Milestones

| Milestone | Theme | Exit test |
|---|---|---|
| M0 | workspace, core model, config, store, IPC | `agenthound config show` and a round-trip event write work |
| M1 | inventory | fake home scan finds every family, negative home finds none |
| M2 | sensors | a real session produces read/net/config events within budget |
| M3 | detection | AI-REL-001, AI-EXF-014, AI-CAN-001 fixtures are green |
| M4 | alerting | headless install delivers one critical to a local webhook fixture |
| M5 | desktop app | wizard → scan → settings round-trip, under the memory budget |
| M6 | ship | signed release artifacts, `cargo deny`/`audit` clean |

Order is dependency order, not priority order. Nothing in M2 is started before M0's IPC
exists, because every sensor is proven through it.

## Budget

| Artifact | Budget |
|---|---|
| `AGENTS.md` | ≤ 120 lines |
| `state.md` | ≤ 80 lines |
| one log file | ≤ 120 lines |
| one task entry | ≤ 25 lines |
| files read per turn | ≤ 5 |

Exceeding a budget is a planning bug: compress the artifact, do not raise the limit.
