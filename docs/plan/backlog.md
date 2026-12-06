# Backlog

Status lives in [`state.md`](state.md). Card shape: **ID** · **S** size (`S` < 30 min, `M` one
turn, `L` two turns — split before starting) · **Dep** · **Deliverable** · **Read** (the only files
to open) · **Verify** (the one command that proves it). A card without `Verify` is not ready.

T-001–T-290 are done; each one is a commit (`T-0xx: …`) and its behaviour is in the specs and
`docs/`. This file lists only what is still open.

## Open after v0.1.0

| ID | S | Dep | Deliverable | Verify |
|---|---|---|---|---|
| T-278 | M | T-271 | The WARM-quiet cost does not scale with the machine: the network sampler reads only the session pids' sockets (no whole-table `sock_diag` dump per sample) and the three samplers share one wakeup | `idle_budget_warm_quiet_` ≤ 1 wakeup/s and < 0.2 % CPU on a host with 500 open sockets |
| T-279 | M | T-268 | Under the procfs poll, a session child's connection that closes inside one poll interval still becomes a `net.egress` row | `scripts/no-agent.sh cargo test -p daemon --test runtime runtime_egress_` |
| T-280 | S | — | **Spec card (docs only).** First-seen per IP or per IP:port, and what loopback means, so one agent's local traffic cannot hide another's localhost upload (`docs/detection-spec.md` §2) | the decision is in the spec |
| T-281 | M | T-273, ADR-0013 | The hidden window releases its WebKit web process (tray state well below the open window) without breaking the tray menu | measured with ADR-0013's method |
| T-275 | M | T-204, T-268 | **Deferred by the user (2026-12-06).** With `CAP_SYS_ADMIN` in the initial namespace, a fanotify reader names the pid behind a secret read (`reader: pid`); Doctor and `status.get` say `fanotify` only while that reader runs | `cargo test -p sensors fanotify_` (positive on a root VM, logged; "not verified" is allowed) |

## Deferred on purpose

Windows sensors (v1.0), the eBPF profile beyond the SNI/plaintext gates, the masking proxy, the
config guard, team mode and the IOC feed. Each needs an ADR before code.

## Planning notes

- New card: add a row with a `Verify`, append it in dependency order, and name it in `state.md`.
- Splitting a card: replace the row with two, keep the first ID, suffix the second (`T-033b`).
- Keep `state.md` under ~60 lines; this file is edited on planning only.
