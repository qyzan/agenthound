# Spike T-094 — inotify event rate on agent config and project secret files

Measured 2026-12-03 on the machine this card ran on: Ubuntu 26.04, Linux 6.x inotify, npm 11.19.1,
rustc/cargo 1.100.1. Every run uses a throwaway sandbox: a fake `$HOME` with `.claude/` (settings +
`.credentials.json`), `.npm/`, `.cargo/`, and a project with `.env`, `.claude/settings.json`, a
`package.json` (express 4.21.2) and a small crate (serde + serde_json).

Reproduce:

```bash
cargo run -p xtask -- spike inotify --workload npm,cargo,editor   # four rows per workload
cargo run -p xtask -- spike inotify --workload cargo --paths      # + the paths that were touched
```

## What is watched

Directory watches (never file watches) on `home/.claude`, `home/.npm`, `home/.cargo` and the project
tree, with the mask a file sensor needs (`create`, `modify`, `close_write`, `moved_to`, `moved_from`,
`delete`, `attrib`, `move_self`, `delete_self`, `ignored`). inotify is not recursive: the spike walks
the tree at start and re-walks every directory that appears, to depth 6.

## Results (two runs; the range is run-to-run variance)

| Workload | Duration | Raw events | Mean | Worst 1 s | Peak (100 ms) | Paths | Watches | Debounce 200 ms |
|---|---|---|---|---|---|---|---|---|
| `npm install` (express) | 1.30–1.38 s | 3,730–3,774 | 2,708–2,907/s | 2,869–2,929/s | 14,460–14,930/s | 1,235 | 629 | 1,240–1,256 reports (67 % folded) |
| `cargo build` (serde, serde_json) | 3.82–3.95 s | 338–370 | 88–94/s | 288–319/s | 1,490–2,820/s | 145–148 | 151 | 151 reports (56–60 % folded) |
| editor save (write→rename, ×20) | 0.50–0.51 s | 203 | 401/s | 203/s | 430/s | 4 | 8 | 12 reports (95 % folded) |

Rate histogram (event/s in 100 ms windows), first run:

```
npm     0/s 1 · 10-99/s 2 · 100-999/s 3 · >=1000/s 7
cargo   0/s 33 · 10-99/s 4 · 100-999/s 2 · >=1000/s 1
editor  100-999/s 5
```

## Answers

**Does the 200 ms debounce hold?** Per path, yes: it folds 95 % of an editor burst, 67 % of an
`npm install` burst and ~58 % of a build. But it does not bound the *aggregate*: one `npm install`
still produces ~1,250 reports because the burst touches 1,235 distinct paths. Per-path debouncing is
the right shape, and it is not enough on its own for installs.

**Is the rate over the trigger?** The card's threshold is > 500 events/s sustained or > 20k burst →
per-class debounce or directory-mtime widening. `npm install` reaches **2,869–2,929 events/s over a
full second** — nearly 6× the threshold — with a 100 ms peak of ~14,900/s. `cargo build` and editor
saves stay under 500/s sustained (319/s and 203/s worst seconds). Bursts are ~3.8k events, well
below the 20k figure.

**So: installs need a second mechanism.** Suggestions that follow from the numbers, not yet decided
by this spike: suppress or widen per *class* while a package-manager process is running (the burst
is 100 % `Raw` under `node_modules`/`target/`), or coalesce by directory mtime so one install
becomes a handful of events. Agent config dirs are not what churns — the burst is dependency trees
inside the project, which is why the class filter is the cheap lever.

**Does write→rename keep attribution?** With a **directory** watch, yes: 20 of 20 saves report
`MOVED_TO` for the final name (`project/.env`). A **file** watch on the same `.env` gets 3 events
and then `IN_IGNORED` — it dies with the inode. This is exactly why `ARCHITECTURE.md` §6.3 says
watch directories, not files; the spike confirms the failure mode is real, not theoretical.

## What this changes for the sensor

`crates/sensors/src/sensor_file.rs` polls the directory every 100 ms instead of using inotify. Two
consequences the numbers make concrete:

1. A 100 ms poll sees at most ~10 samples/s per path no matter how loud the source is, so the
   package-install burst arrives as a handful of changes — the debounce rarely fires, but events
   *between* polls are lost (a write and a rename inside one tick collapse into one final stamp).
2. Attribution survives because the poll keys on the path rather than the inode, which is the same
   strength the directory watch has — at the cost of never seeing the intermediate state.

The spike does not change the sensor; it sizes the problem for T-020.

## Limits

- One machine, one distro, warm caches (second npm run reuses the cache: the first cold run had the
  same shape, ~2.9k/s).
- Depth 6 catches `node_modules` and `target`; a real daemon must bound the walk too, and 629
  watches for one install is the cost of doing it with plain inotify.
- The workloads run with a sandboxed `HOME`/`CARGO_HOME`; `RUSTUP_HOME` is inherited so the
  toolchain is found. A build whose target directory already exists produces far fewer events.
- Editor saves are simulated (write temp + rename, 25 ms apart), not produced by a real editor.
