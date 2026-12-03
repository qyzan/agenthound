# ADR-0002 — Metadata-only evidence, keyed digests

**Status:** accepted · **Date:** 2026-11-30

## Context

To detect a leak, the monitor must know that a secret was read and that bytes left
the host. It does **not** need the secret itself. Any design that stores values
turns the monitor into a new, highly attractive target — and makes incident reports
unsafe to share.

## Decision

- Never persist a secret value. Persist `label`, `length`, and
  `digest = HMAC-SHA256(per-install salt, value)`.
- Redaction is enforced in the storage writer, not in each sensor. A write containing
  a known value aborts and emits `internal.redaction_failure`.
- Exported bundles go through the same writer path, so a bundle cannot leak a value
  even if a sensor captured one.
- Network capture is metadata-only: destination, SNI, byte counts. No payload bodies
  are stored; a canary byte match is a boolean produced in memory, not a capture.

## Consequences

- Same secret is linkable across events on one machine (useful: "this key was read
  three times"), and meaningless off-machine (no cross-user comparison, no rainbow
  table value).
- Canary detection still works: the marker is known to the daemon by design and is
  matched against hook-reported URLs (unprivileged), DNS/SNI names with capture, or
  plaintext bytes via the proxy or a high-fidelity sensor — no stored value is needed.
- Cost: we cannot show the user *which* value leaked. We show the label and the
  path. That is the right trade — the user can look it up locally.

## Alternatives

- **Store values encrypted at rest** — still a target, still a liability, no detection
  benefit.
- **Store a plain hash** — offline-guessable for short/low-entropy secrets, and
  comparable across machines.
- **Store nothing, alert only** — breaks evidence and incident review.
