# ADR-0001 — Rust core, single static binary

**Status:** accepted · **Date:** 2026-11-30

## Context

The daemon runs continuously on a developer laptop next to editors, browsers, and
build tools. It must poll `/proc`, watch files, parse sockets, and hold a small
in-memory graph. Users install it the way they install `ripgrep`, not the way they
install an EDR agent: one command, no runtime, no service manager to learn.

Candidate stacks: Go, Rust, Node/TypeScript, Python.

## Decision

Rust for the daemon, sensors, correlator, and CLI. One static binary per platform.
TypeScript only for the desktop UI layer (ADR-0006).

## Consequences

- Predictable memory (no GC pauses), which matters for a 150 MB RSS budget and for
  latency guarantees on event ingestion.
- Native access to `procfs`, `libproc`, `inotify`, `FSEvents`, and (optionally) eBPF
  via `aya` without cgo or FFI bridges.
- Cross-compilation is real: `x86_64`/`aarch64` for Linux and macOS from CI.
- Cost: slower iteration than Go or TypeScript, and a higher contribution bar.

## Alternatives

- **Go** — simpler onboarding and good concurrency, but GC pressure under bursty
  event rates and weaker control over allocation in the hot path.
- **Node/TypeScript** — fastest to write, but a runtime dependency, higher baseline
  RSS, and no credible eBPF path.
- **Python** — best for the detection logic, worst for a resident daemon and for
  packaging a single binary.
