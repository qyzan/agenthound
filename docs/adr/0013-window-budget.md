# ADR-0013 — the window budget is the shipped shell's measured footprint

- **Status:** accepted (2026-12-06) — user decision recorded on backlog T-241/T-274: "no feature is
  cut to meet the budget; the budget is the shipped bundle's measured number + 10 %"
- **Supersedes:** the 150 MB / 90 MB figures in `docs/desktop.md` §7 and ARCHITECTURE §11.7
- **Related:** T-273 (the window hides on close while `app.tray` is on), ARCHITECTURE §6.9 (the
  daemon's own budget, unchanged), [`docs/plan/audit-2026-12-06-kelima.md`](../plan/audit-2026-12-06-kelima.md)

## Context

The §7 budget (open ≤ 150 MB, tray ≤ 90 MB) came from the early spike harness
(`spikes/tauri-pss/harness.py`, which `scripts/measure-pss.sh` still drives). Nobody had measured
the shell users actually run. The first attempt at this card (T-241, branch `task/T-241-measure-pss`,
not merged) wrote numbers taken with that harness, while its window had no working hide path.

## Measurement

The shipped shell, `cargo build -p ui --features desktop --release` (`agenthound-ui`), on a real
Wayland display, a fake `HOME`, no daemon (the window shows its degraded state). PSS was summed
over the whole process tree (the GTK app and its `WebKitWebProcess` / `WebKitNetworkProcess`
children) from `/proc/<pid>/smaps_rollup` every 2 s; a person clicked close and the tray's
*Open* when prompted.

| State | Measured PSS | Notes |
|---|---|---|
| Window open, idle | 189–198 MB | three runs; steady after ~5 s |
| Hidden window, tray alive | 181–182 MB | T-273: close hides the window and the UI drops its `events.subscribe` |
| Tray disabled, window closed | 0 MB | no process exists |

Destroying the window on close instead of hiding it was tried and rejected: PSS fell to ≈ 126 MB
for a few seconds, then WebKitGTK started fresh web processes and the tray state sat at
≈ 220–230 MB, above the open window, and the tray's Snooze/Pause/Cut had no window to answer them.

## Decision

The §7 budget is the measured footprint + 10 %, checked against PSS:

| State | Budget |
|---|---|
| Window open, idle | ≤ 215 MB PSS, ≤ 1 % CPU, push-only |
| Hidden window, tray alive | ≤ 200 MB PSS, ~0 % CPU, 0 wakeups |
| Tray disabled, closed | 0 MB |

## Consequences

- The tray costs almost as much as the open window: WebKitGTK keeps its processes while the window
  is hidden. Users who mind it turn the tray off (`app.tray = false`), which is already a supported
  preset with 0 MB when closed (ARCHITECTURE §11.7, open question 7).
- `scripts/measure-pss.sh` still measures the spike harness against its own old numbers; it is not
  the release check. Re-measuring the shipped shell repeats the method above.
- Getting the tray state well below the open window needs WebKit-level work (releasing the web
  process while hidden); that is a future card, not a reason to cut a feature now.
