# ADR-0014 — what `detect.preset` switches: depth and permission profiles

- **Status:** accepted (2026-12-05) — user decision
- **Unblocks:** T-230; T-201, T-203, T-204 and T-211 read this decision
- **Related:** ARCHITECTURE §6.3/§6.4/§6.9, [`docs/desktop.md`](../desktop.md) §3,
  [`docs/detection-spec.md`](../detection-spec.md) §1.1/§2, ADR-0005
- **Number:** the plan carded this decision as "ADR-0010". 0010 is already the posture
  decision (T-137) and 0011–0013 are reserved for the rule-bundle, wrapper and
  window-budget cards, so this file takes the next free number. Cards naming "ADR-0010"
  for Quiet/Balanced/Strict mean **this** file.

## Context

`detect.preset` already exists: `Preset { Quiet, Balanced, Strict }`, lower-case in the
config file, `Balanced` the default, and the JSON Schema rejects anything else before
`settings.set` writes it. Nothing reads it, so changing the preset changes nothing — the
third audit listed it among the settings with no effect, and Settings calls it
"Sensitivity".

"Sensitivity" is the wrong model. How loud a finding is already has an owner: scoring
(detection-spec §4) and the digest decide what reaches a user, and `detect.shadow_agents`
decides one rule's behaviour. What actually differs between a cheap and an expensive
daemon is **depth**: whether it reads secret files at all, whether it samples sockets,
and whether it uses a kernel source that needs a capability. That is also exactly what
ARCHITECTURE §6.9's IDLE budget constrains, so the same switch has to name it.

Two constraints, decided by the user on 2026-12-05:

- **Unprivileged first, privileged when available.** The default profile must work with no
  privilege at all. A deeper source is used only when the process already holds the
  capability; the daemon never prompts, `sudo`s, installs a helper or writes a unit.
- **No feature is cut to meet a budget.** The chosen profile is a ceiling the user sets;
  §6.9's governor degrades sampling, never correctness, and says so.

## Decision

`detect.preset` selects a **depth-and-permission profile**: which sources the daemon runs
and which privilege each may use. It does not change a threshold, a score, a severity or
a digest.

### The three profiles

| Source | Quiet | Balanced (default) | Strict |
|---|---|---|---|
| Config dirs (write-only, inotify) | yes | yes | yes |
| Process start/exit | 1 s procfs poll, netlink where available | same | proc connector with `CAP_NET_ADMIN`; the 1 s poll only as a fallback |
| Secret-dir `file.read` | no | open/access via inotify, session-attributed, `reader: session` | fanotify names the pid, `reader: pid`, with `CAP_SYS_ADMIN`; Balanced's inotify otherwise |
| Session network sampling | none — no net thread, no samples | 250 ms while WARM, session pid set | 250 ms WARM / 100 ms HOT, every session pid including descendants |
| `net.egress` bytes | none, because no row is produced | `sock_diag` `tcp_info` at close, the user's own session sockets | same, for every session pid |
| HOT when a trigger fires (§6.4) | not applicable | stays at WARM intervals | 250 ms process, 100 ms network |
| Rules evaluated | cheap gate + D1/D2 | the full §3 set | the full §3 set |
| Privilege used | none | none | only capabilities the process already has |

Balanced is the profile every other card is written against: T-203's secret watcher, T-201's
egress rows and T-205's AI-EXF-014 are its shape. Strict adds a source, never a permission
prompt. Quiet keeps exactly the two sources that need no watch beyond the config dirs, so
it is the profile for a machine where even a secret-dir watch is too much.

### Rules that make the profiles implementable

1. **A profile is a ceiling, not a request.** Strict on a process without a capability
   runs Balanced's source for that layer. The downgrade is reported, never silent:
   `status.get` and `doctor.report` name the source actually in use (§6.9 treats silent
   degradation as a bug).
2. **Quiet does not evaluate D3/D4.** That is what its `Preset` doc comment already says
   ("Quiet drops D3/D4 from the digest; D1/D2 still page") and it follows from having no
   egress rows: D3/D4 rules whose only evidence is `net.egress` cannot fire. D1/D2 — the
   canary and the agent-credential read — still page.
3. **A preset is not `sensors.high_fidelity`.** That key stays the explicit, user-run
   privileged capture (SNI/payload, shown with its command per §3.1 rule 5). Strict uses
   what the process already has and asks for nothing.
4. **Applied at start and on change.** The daemon rebuilds its sensor set when the preset
   changes. A source that cannot be replaced in place reports *restart required* and offers
   the button instead of pretending the change took effect (§3.1 rule 4).
5. **An unknown preset never reaches the daemon.** The schema refuses it before write, as
   `settings.set` already does for `paranoid`.

### What each profile should cost at IDLE (§6.9)

The thresholds are not touched by this ADR: < 0.1 % CPU, ≤ 0.2 wakeups/s, < 1 MB/h.

| Profile | Network sampling at IDLE | Extra watchers | Dominant IDLE term | Expectation |
|---|---|---|---|---|
| Quiet | none (0 /s) | none | the process poll (1 s) and the run loop | the cheapest profile; no WARM sampling to pay for |
| Balanced | none at IDLE; 4 /s while WARM | one per secret dir | unchanged at IDLE: the poll and the rows appended at idle dominate | the shipped build. T-184 measured 0.848 wakeups/s, 0.200 % CPU, 48.8 MB/h on an empty home — over all three, from the poll and the idle appends, not from this switch |
| Strict | none at IDLE | secret dirs, event-driven connector | the connector is quiet when nothing runs and removes the 5 s poll (≈ 0.2 /s) | expected *lower* IDLE wakeups than Balanced; measured by T-230, not here |

The numbers above are expectations except T-184's measurement of the current build. The
profile does not decide whether the budget passes; it decides what a passing build is
allowed to spend its wakeups on.

## Consequences

- T-230 reads this table instead of inventing a meaning for `detect.preset`, reports the
  active profile and each source in `status.get`/Doctor, and measures the per-profile
  budget.
- T-203 implements Balanced's secret watcher; T-204 adds Strict's two privileged sources
  with a capability probe; T-201 produces `net.egress` only where the profile samples.
- Quiet becomes a real, testable claim: no net sensor thread and no secret watcher.
- `docs/desktop.md` §3 gains the three-profile table next to the control, so the setting
  stops calling itself sensitivity.
