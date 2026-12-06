# Work plan

Two files, two jobs. Nothing here duplicates the architecture; this is about *how* the work gets
done by agents with a small context window.

| File | Job | Size limit | Mutability |
|---|---|---|---|
| [`state.md`](state.md) | the board: what is happening now | ~60 lines | rewritten every card |
| [`backlog.md`](backlog.md) | the open cards, with inputs and a done test | a screen | edited on planning only |

`../AGENTS.md` is the contract that makes an agent read these instead of the whole repo. The
per-card working notes (`log/`) and the audits are local only and are not part of the repository;
the git log is the durable record — one commit per card.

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

A card without `Verify` is not ready to start. If an agent cannot satisfy `Verify` without reading
a sixth file, the card is too big — split it.

## Milestones

| Milestone | Theme | Exit test |
|---|---|---|
| M0 | workspace, core model, config, store, IPC | `agenthound config show` and a round-trip event write work |
| M1 | inventory | a fake home scan finds every family, a negative home finds none |
| M2 | sensors | a real session produces read/net/config events within budget |
| M3 | detection | every shipped rule's fixtures are green, positive and negative |
| M4 | alerting | headless install delivers one critical to a local webhook fixture |
| M5 | desktop app | wizard → scan → settings round-trip, under the memory budget |
| M6 | ship | release artifacts build, `cargo deny`/`audit` clean |

Order is dependency order, not priority order.

## Budget

| Artifact | Budget |
|---|---|
| `AGENTS.md` | ≤ 120 lines |
| `state.md` | ~60 lines |
| files read per turn | ≤ 5 |

Exceeding a budget is a planning bug: compress the artifact, do not raise the limit.
