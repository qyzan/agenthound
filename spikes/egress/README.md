# Spike S1 — unprivileged egress attribution

Throwaway measurement code for backlog T-090, not shipped product code.

- `scan.rs` — the measured sampler (Rust 1.100, std only): parses `/proc/net/tcp{,6}`
  for ESTABLISHED sockets, maps inode → pid via `/proc/<pid>/fd`, optionally restricted
  to the process tree of a root pid. Prints CPU, per-tick cost, context switches.
- `scan.c` — the original C prototype, kept as a cross-check; both land within noise.
- `harness.py` — local server that holds connections 200–800 ms, a fake agent that
  spawns workers making those connections (TCP and real HTTPS), and the coverage
  analysis. `out/` is generated and not committed.

Run:

    rustc -O -o out/scan scan.rs          # measured binary
    gcc -O2 -o out/scan-c scan.c          # optional cross-check
    python3 harness.py smoke              # sanity
    python3 harness.py run                # matrix, writes out/results.json
    python3 harness.py extra              # tree-scoped, lineage refreshed every 10 ticks

    # use the C binary or tag a run without overwriting earlier results:
    AGENTHOUND_SCAN=$PWD/out/scan-c AGENTHOUND_TAG=c- python3 harness.py run

Note: the sampler must handle SIGTERM (the harness stops it that way); without a handler
no summary is printed and every CPU number comes back null.

The Verify the backlog card now names runs the same measurement from the workspace:

    cargo run -p xtask -- spike egress --requests 50

It measures every interval in one table (2 s, 500 ms, 250 ms, 100 ms), prints coverage, tick
cost, sampler CPU, wakeups and RSS, and exits nonzero below 90 % coverage at the 250 ms WARM
interval (`xtask/src/spike_egress.rs`).

Result and conclusion: `docs/plan/log/2026-12-01.md`, section "Spike S1"; re-measured
2026-12-04 in the T-090 log entry.
