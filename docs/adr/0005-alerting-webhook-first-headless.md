# ADR-0005 — Alerting is webhook-first; the dashboard is optional

**Status:** accepted · **Date:** 2026-12-01

> **Update 2026-12-01 ([ADR-0006](0006-desktop-app-first.md)):** the optional web
dashboard named below is replaced by a desktop app that is the default triage
surface. The delivery decisions in this ADR — envelope, sink adapters, privacy
levels, spool, headless parity — are unchanged.

## Context

The people this tool protects do not want another dashboard. They already live in a
chat app, and the alert they will actually read is the one that reaches their phone.
Meanwhile a local web UI is expensive to build, is a second attack surface on
`127.0.0.1`, and — for a laptop monitor — is the component that most often justifies
not installing the tool at all. But the evidence lives on the machine, so some local
surface is still needed for triage.

The earlier drafts assumed TUI + optional dashboard and treated notification as a
side effect of the `actions` crate.

## Decision

1. **Delivery is a subsystem, not a side effect** (`crates/alert`): normalized
   envelope → per-sink renderer → bounded disk spool → sender with retry.
2. **Headless is a supported first-class mode.** `agenthound up --headless` runs all
   sensors, the detector, the audit log, sinks, and the dead-man switch, with no UI
   process at all.
3. **The audit log is mandatory; every remote sink is optional.** Nothing is ever
   only-delivered-remotely, and `--no-egress` leaves a complete local record.
4. **Chat platforms are reached with plain HTTP + data-driven templates**, no SDKs and
   no OAuth beyond a bot token. Adding a platform is a template change, not a release.
5. **Remote sinks default to `minimal` privacy** — rule, severity, agent family,
   path class, destination domain. Concrete paths and config keys require opting a
   sink up to `standard`.
6. **No inbound listener.** Platform buttons that need a callback use an
   `agenthound://` deep link into the app; otherwise alerts carry the CLI command.

## Consequences

- The minimum viable install is: daemon + one webhook. A desktop app (ADR-0006) is
  the default triage surface on a laptop, never a prerequisite for delivery.
- Every alert has two representations (envelope + rendering) that must both stay
  secret-free; the redaction test covers both.
- Headless deployments must be superviseable without a UI, so `doctor`, exit codes,
  and the dead-man switch carry the health story that a dashboard would otherwise
  carry.
- Privacy levels add a config surface and a support question ("why is the path
  missing?") — answered by printing the effective level per sink.
- Cost: chat delivery depends on a third party by definition; a self-hosted `matrix`,
  `ntfy`, or `gotify` sink is the documented answer for anyone who objects.

## Alternatives

- **Dashboard-first, notifications later** — rejected as a *delivery* strategy:
  notifications reach a phone that is already in someone's hand, a dashboard does not.
  Triage still needs a local surface, which ADR-0006 answers with a desktop app.
- **Only a generic webhook, let users integrate** — rejected as the sole answer:
  correct escape hatch, but pushes the five-line rendering, dedupe, and retry
  semantics onto every user, which is exactly the work this tool should absorb.
- **Cloud relay service** — rejected: a service that carries findings is a service
  that carries evidence, contradicting ADR-0002 and local-first.
- **Bundling every platform SDK** — rejected: dependency and breakage cost per
  platform, and it breaks the single-static-binary constraint (ADR-0001).
