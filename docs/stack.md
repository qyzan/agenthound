# Stack

Chosen, not aspirational: every row is a decision. Changing one needs an ADR
([ADR-0001](adr/0001-rust-single-binary.md), [ADR-0006](adr/0006-desktop-app-first.md)
constrain the two big ones).

Selection rule: **memory per feature and tooling that catches mistakes**, in that order,
with "one language for kernel-adjacent code" as a tiebreak. This is a monitor that must
run at < 0.1 % CPU and ≤ 60 MB RSS while a developer works, on a laptop where Node is
already the heaviest thing.

## Languages

| Layer | Language | Why this, why not the alternative |
|---|---|---|
| daemon, sensors, detection, alerting, CLI, TUI | **Rust** (2024 edition, MSRV 1.89) | no GC and no runtime: a few hundred KB baseline and no pause spikes while sampling sockets. Go would work but needs cgo (or a second language) for eBPF and inotify ergonomics; C++ loses memory safety in the exact code that parses attacker-controlled input |
| desktop shell | **Rust** (Tauri 2) | reuses the same crates; one process model for socket, config, and crypto |
| desktop UI | **TypeScript + React 19** | contributor pool and type tooling; the webview dominates memory anyway, so a 45 KB runtime is not the deciding factor |
| build/CI glue | **Bash + GitHub Actions**, `xtask` in Rust | no second package manager; `xtask` keeps release logic typed and testable |
| rules, signatures, config | **YAML / TOML / JSON data** | no code execution in a rule bundle; signed as data (ADR-0003) |

Explicitly rejected: Node/Bun/Python daemon (runtime + GC + packaging weight), Electron
(~150 MB baseline for a security tool), a Rust GUI framework (slower to build the
settings surface; revisit only if the webview budget fails), anything requiring a
JVM/.NET runtime.

## Crates

| Concern | Choice | Memory / correctness reason |
|---|---|---|
| async runtime | `tokio` (multi-thread, no `full` feature) | ~1–3 MB; blocking sensors stay on their own threads, so no async fs/net zoo |
| storage | `rusqlite` (bundled SQLite), WAL, **single writer thread** | sync API removes a connection pool and an async layer; bundled avoids a system SQLite version cliff |
| fs events | `notify` | inotify / FSEvents / kqueue behind one API; no polling watcher |
| process events | `procfs` + `nix`, netlink proc connector via `libc` | /proc parsing is cheap and needs no privilege; connector gives exec/exit without polling |
| sockets → pid | `procfs` inode mapping + `netlink` (Linux), `libproc` (macOS) | existing kernel tables, no packet capture |
| high fidelity | `aya` behind `linux-ebpf` | pure Rust, no libbpf C dependency, keeps the static-binary promise |
| CLI | `clap` v4 (derive) | one definition feeds `--help`, completion, and validation |
| config + schema | `serde` + `toml`, `schemars` | one schema generates the JSON Schema used by the app and by `config set`, so GUI and CLI cannot drift |
| IPC types | `serde` + `ts-rs` | TS types generated from Rust; a renamed field fails the build instead of the UI |
| rules | `serde` + `serde_yaml_ng` | maintained YAML fork; if it stalls, `saphyr` is the fallback and stays behind the same loader |
| rules bundle fetch | `reqwest` (blocking, `rustls`) — the sink client | one HTTP client and one TLS stack for every egress, the bundle included ([ADR-0011](adr/0011-rule-bundles.md)) |
| rules bundle signature | `ring` Ed25519 — already in the tree through `rustls` | verifies a signed bundle with the crypto the binary already carries; no second signature crate (ADR-0011) |
| digests | `hmac` + `sha2` (RustCrypto), `zeroize` | small, audited; `zeroize` scrubs canary and secret buffers after use |
| time | `time` (no tz database needed) | timestamps are UTC + monotonic; no `chrono` pull-in |
| logging | `tracing` + JSON layer | structured fields, level-filtered; the writer never sees a raw value |
| TUI | `ratatui` + `crossterm` | ~1 MB, no alternate screen stack, works over SSH |
| desktop | Tauri 2 + `wry`/WebKitGTK, React, Vite, `zustand` | system webview, small shell, no Redux-sized state layer |
| tests | `insta` (snapshots), `proptest` (classifier/digest), `criterion` (opt-in) | snapshots catch payload regressions; property tests catch path-classification mistakes |
| supply chain | `cargo deny`, `cargo audit`, `cargo-cyclonedx`, `cargo bloat` | license and advisory gates in CI, an SBOM per package; `bloat` keeps the binary honest |

Not chosen, on purpose: `sqlx` (async pool for one writer), `serde_yaml` (unmaintained),
`anyhow` at library boundaries (typed errors where callers must branch), `reqwest`'s
default TLS stack in the daemon (alerts use `rustls`, one implementation everywhere),
`ed25519-dalek`/`minisign` for bundle signatures (`ring` is already there, ADR-0011).

## Tooling

| Job | Tool |
|---|---|
| build cache | `sccache` |
| release artifacts | `cargo-dist` (archives, `.deb`, `.rpm`, Homebrew tap, notarized `.dmg`) + Tauri bundler for the app |
| lint/format | `rustfmt`, `clippy -D warnings`, `prettier`/`eslint` for `ui/` |
| perf gates | `criterion` benches + a CI job that fails on >10 % regression of the ARCHITECTURE §6.9 budgets |
| memory measurement | `/proc/<pid>/smaps_rollup` (PSS) on Linux, `footprint` on macOS — RSS overcounts shared WebKit libraries |

## Dependency policy

- Pin exact versions in `Cargo.lock`, review diffs in CI, no `*` requirements.
- Default features off; every feature must be named in a task card.
- A new crate needs: license allowlist pass, advisory pass, and one log line saying why
  the existing set could not do it.
- Anything that links C (other than bundled SQLite) is a design question, not a detail —
  it breaks the static-binary and cross-compile story.

Gates (card T-061): `deny.toml` holds the license allowlist (Apache-2.0, MIT, MIT-0, BSD-3-Clause,
BSL-1.0, CC0-1.0, CDLA-Permissive-2.0, ISC, MPL-2.0, Unicode-3.0, Unlicense, Zlib), denies wildcard
requirements and any
registry other than crates.io, and has an empty advisory ignore list. `cargo deny check` and
`cargo audit` run on every PR, and `scripts/sbom.sh` writes a CycloneDX 1.6 file per package.
MSRV is 1.89 because rusqlite 0.41 (libsqlite3-sys 0.39.1, SQLite 3.54.1) is the first release that
carries the fix for RUSTSEC-2026-0459.
