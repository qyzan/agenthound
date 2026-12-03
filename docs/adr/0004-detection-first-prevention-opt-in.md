# ADR-0004 — Detection first, prevention opt-in; no sandboxing

**Status:** accepted · **Date:** 2026-11-30

## Context

A monitor that blocks is more useful in theory and more dangerous in practice. A
false positive that stops an agent mid-task costs a developer an afternoon; two of
them and the tool is uninstalled. Meanwhile, real containment requires kernel support
that differs per OS and per vendor, and a half-built sandbox creates false confidence.

## Decision

1. **v0.1 ships detection only.** No blocking, no process killing, no quarantine.
2. **Prevention arrives in v0.3, opt-in and narrow:** a masking proxy (`agenthound
   run -- claude`) and a config guard that can revert or refuse a hijacked config.
3. **No sandbox.** We do not attempt to contain the agent. That is the OS's and the
   vendor's job; pretending otherwise is the most expensive kind of wrong.

## Consequences

- Install is safe by default; the worst case of a bug is a noisy alert, not a broken
  build.
- Detection quality is the product's only defence against being uninstalled, which
  forces the tiering and FP budget described in
  [`../detection-spec.md`](../detection-spec.md).
- Users who want blocking get a documented, reversible action list rather than an
  opaque policy engine.
- Cost: during the window between detection and user action, damage can continue.

## Alternatives

- **Block by default** — rejected: uninstall risk and support burden outweigh the
  benefit at this maturity.
- **Full sandbox** — rejected: per-OS kernel work, macOS entitlements, and a false
  sense of security; also fights the vendor's own sandbox.
- **Only detection, no prevention ever** — rejected: masking output is the single
  highest-leverage control for the `read → model context` path.
