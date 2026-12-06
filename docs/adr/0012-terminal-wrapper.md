# ADR-0012 — terminal wrapper: `agenthound run`, the shell block, and how it is undone

- **Status:** accepted (2026-12-06) — user decision (backlog T-233; M6.10 intro: "`rules.channel`
  and `prevent.wrapper` get an ADR before code")
- **Unblocks:** T-234
- **Related:** ARCHITECTURE §11.4 (*Protection (v0.3)*), §13 (prevention layer), §11.8 (what the app
  cannot do), ADR-0004 (detection first, prevention opt-in), ADR-0002 (metadata only),
  [`docs/desktop.md`](../desktop.md) §3 (`prevent.wrapper`, *Install terminal wrapper*),
  [`docs/threat-model.md`](../threat-model.md) §7 (no machine-wide interception),
  [`docs/plan/audit-2026-12-05-ketiga.md`](../plan/audit-2026-12-05-ketiga.md) (prevention gaps)

## Context

ARCHITECTURE §13 lists `agenthound run -- claude` first among the three v0.3 prevention controls,
and §11.4 keeps the masking proxy deliberately *not* a global switch: it "wraps one specific agent
launch", and the app "offers *launch through the proxy* for sessions it starts and *install wrapper*
for the terminal". desktop.md §3 spells the control out — *Install terminal wrapper* "adds a shell
function/alias plus a PATH shim so `claude` resolves to `agenthound run -- claude`; shows *installed*
state from the shell config it detects" — and adds the limit "does not edit a shell file the user did
not confirm". The Agents screen "shows each running session as `proxied` or `direct`".

What exists today:

- The CLI has three commands: `up` (run the daemon), `agents` (print the install registry) and
  `config get|set|show`. There is no `run`, no wrapper, no shell-file edit, and no installer.
- Nothing in the daemon or the IPC surface calls a session `proxied`. `agents.list` is the
  *inventory* of installs and carries no running state at all (`ui/src/agents/Agents.tsx` says so);
  the daemon's own `Session` is a per-run aggregate (`pid → first seen`), not a list anybody can read.
- Secrets are masked nowhere. The masking proxy of ARCHITECTURE §13 — keychain injection, keyed-digest
  substitution in child output — does not exist, and this ADR does not build it.

So `prevent.wrapper` is a row in a settings table with no decision behind it: what the command does,
which files it edits, what "proxied" is allowed to claim, and how a user gets their shell back are all
unwritten. T-234 cannot start without that decision, because a wrapper is the one control that
modifies a file outside agenthound's own store.

## Decision

### 1. `agenthound run` — the minimum, and only the minimum

```
agenthound run -- <agent> [args…]
```

`run` starts the agent named after `--` as its own child, records the session with the daemon, and
exits with the child's status. Everything after `--` is the agent's command line, unparsed by us —
`agenthound run -- claude --model sonnet -p hello` runs exactly `claude --model sonnet -p hello`.
Missing `--` or an empty command is a usage error (exit 2), never a guess.

At minimum `run`:

1. **Requires a live daemon.** It connects to the socket the same way every other client does and
   refuses (exit 3, one line naming the exact command to start it) when there is none. It never
   starts a daemon itself: the daemon's lifetime belongs to the service or the app, and a second
   daemon for one terminal would fight the first for the store. It also never falls back to running
   the agent unrecorded — a wrapper that silently does nothing is worse than no wrapper.
2. **Resolves the real binary, not the shim.** The shim directory of §3 is removed from the PATH
   used for the lookup, so `claude` under the wrapper resolves to the agent and not to the shim that
   launched `run`. If no binary is found it exits 127 with the name it looked for.
3. **Mints the session id, then announces the session**: the id has to be in the child's environment
   from its first instruction, so the wrapper (not the daemon) mints it — `wrapped-<own pid>-<nanos>`
   — spawns the child with it, and only then calls `session.open { id, pid, family, argv0 }` with the
   child's pid, the family the registry gives that binary (`claude-code`, `codex`, or the basename
   when the registry does not know it), and `argv0`. The daemon stores that id, so the row and the
   process name the same thing from the first second.
4. **Marks the environment of the child only**: `AGENTHOUND_SESSION=<id>` and `AGENTHOUND_WRAPPER=1`,
   added to the inherited environment. Descendants inherit them, so the process sensor's rows and
   the session line up without any new rule input: rules never read either variable (ADR-0002,
   detection-spec §7), they are labels for the row.
5. **Passes the terminal through untouched**: stdin, stdout, stderr, the working directory, the
   environment, and `SIGINT`/`SIGTERM`/`SIGHUP` forwarded to the child. It prints nothing of its own
   on success — no banner, no prompt, no colour.
6. **Closes what it opened**: `session.close { id }` when the child exits. If `run` itself is killed
   first the call never happens — which is why the daemon also drops a claimed row whose pid is gone
   (§2), so an interrupted launch leaves nothing behind either way. If the daemon is gone by the time
   `run` closes, the call is skipped, not retried and not logged to the terminal.
7. **Mirrors the exit status**: the child's code, or `128 + signal` when it died of a signal.

What `proxied` means **today**: *this session was launched by agenthound, so it is attributed and
visible*. It does **not** mean secrets are masked — nothing is masked until the proxy of ARCHITECTURE
§13 ships, and the word is the one desktop.md already promises, so the screen and the docs keep one
vocabulary. The proxy, when it comes, changes what `run` does *inside* the child (inject, mask) and
does not change the marking.

`run` records a session; it fabricates no events. `proc.exec`, `net.egress` and the rest still come
from the sensors, exactly as for an agent started by hand.

### 2. What the daemon keeps

Two new method groups, no new stored state:

| Method | Args → answer | What it does |
|---|---|---|
| `session.open` | `{ id, pid, family, argv0 }` → `{ id }` | one row, `mode: "proxied"`, `source: "wrapper"`; the id the wrapper minted is stored as given |
| `session.close` | `{ id }` → `{ closed: true }` | idempotent; an unknown id answers `closed: false` |
| `sessions.list` | `{}` → `[{ id, pid, family, argv0, started_at, mode, source }]` | the rows this daemon holds now |
| `wrapper.status` | `{}` → `{ installed, shell, files: [{ path, sha256_before }], shim_dir, families }` | reads the shell files, never writes |
| `wrapper.install` | `{ confirm: true, families? }` → the same shape | writes §3; refuses without `confirm` |
| `wrapper.remove` | `{}` → `{ removed, files }` | undoes §3; refuses nothing, is idempotent |

`sessions.list` merges the two sources so the Agents screen has one list: rows `run` announced
(`mode: "proxied"`) and agents the daemon saw open a session itself (`mode: "direct"`, `source:
"sensor"`). The daemon's existing `Session` already has the pid and the family; the wrapper rows add
the id and the claim.

A claimed row whose pid no longer exists is dropped when the list is read, so a `run` that died
without closing leaves no row. The claim is **runtime state**, on purpose. It lives in `ApiState` beside the other run facts and is
not written to the store: after a daemon restart an in-flight wrapped session shows `direct` until
the user launches it again. Writing it down would mean a table of pids that outlives the processes
they name, and a stale `proxied` is a lie in the one place the user checks whether they are
protected. A restart is visible in the verdict anyway (the daemon says when it started).

### 3. The shell block, byte for byte

One block per file, delimited so removal is exact. The block carries everything the wrapper needs —
the PATH line, the shim path and one function per installed family — so removal deletes one region
and nothing else.

**bash** — `$HOME/.bashrc`; **zsh** — `${ZDOTDIR:-$HOME}/.zshrc`; **fish** —
`${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish`. The shell to edit is the basename of `$SHELL`;
a shell that is none of the three gets the PATH shim and no config edit, and `wrapper.status` says so
in `shell` (`"unknown"`). A file that does not exist is created with the block alone; a file that
exists is appended to unchanged, first making sure it ends in exactly one newline.

bash/zsh (one function per family from the registry — `claude` here, `codex` gets its own line):

```sh
# >>> agenthound wrapper (managed, v1) >>>
case ":$PATH:" in
    *":${XDG_DATA_HOME:-$HOME/.local/share}/agenthound/bin:"*) ;;
    *) PATH="${XDG_DATA_HOME:-$HOME/.local/share}/agenthound/bin:$PATH"; export PATH ;;
esac
claude() { agenthound run -- claude "$@"; }
# <<< agenthound wrapper <<<
```

fish:

```fish
# >>> agenthound wrapper (managed, v1) >>>
set -l ah_bin (test -n "$XDG_DATA_HOME"; and echo "$XDG_DATA_HOME"; or echo "$HOME/.local/share")/agenthound/bin
contains -- $ah_bin $PATH; or set -gx PATH $ah_bin $PATH
function claude
    agenthound run -- claude $argv
end
# <<< agenthound wrapper <<<
```

Rules that make this reversible:

- **One block, found by its two marker lines.** `install` replaces a block it already finds (same v1
  marker → rewritten in place; an older or unknown marker → refused with the line numbers, never
  edited around), and appends when there is none. Running it twice leaves the file byte-identical.
- **Removal is the inverse region.** Delete from the start-marker line through the end-marker line,
  plus the one newline that separates the block from the text before it; leave every other byte
  alone. A file with no markers is untouched (`removed: false`). A file that held nothing but our
  block and did not exist before install is deleted, so the home comes back as it was.
- **Everything is outside the block.** No completion, no alias, no line elsewhere in the file, no
  edit to `.profile`, `.bash_profile`, `.zprofile`, `.config/fish/conf.d/` or `/etc`. If the user's
  login shell read a different file than the one we edited, the shim still covers it: the function is
  the convenience, the shim is the guarantee.

**The PATH shim** — `$XDG_DATA_HOME/agenthound/bin` (default `~/.local/share/agenthound/bin`), one
executable per family, mode `0755`:

```sh
#!/bin/sh
# agenthound wrapper (managed): remove with `agenthound wrapper remove`
exec agenthound run -- claude "$@"
```

The shim is what catches a launch from a desktop entry, an IDE's terminal, or a non-interactive
shell, where the function is not defined. Removal deletes the files it wrote and the directory when
it is empty, and nothing else in that directory.

### 4. Confirmation, and what the control refuses

desktop.md already decided: "does not edit a shell file the user did not confirm". `wrapper.install`
therefore takes `confirm: true` and nothing else; the app's *Install terminal wrapper* button is the
confirmation (it first renders the exact paths and the exact block — the file list `wrapper.status`
returned — so the user confirms a diff, not a word), and on the CLI it is
`agenthound wrapper install --yes`. Missing confirmation is a refusal with the paths listed, not a
prompt in a context that has no terminal.

It refuses, with the reason and no write: a config file whose markers it does not recognise; a
config file it cannot read or write; a `$HOME` that is not a directory. It does not refuse because a
shell file already defines `claude` — that is exactly the case the wrapper replaces after the user
confirms, and `wrapper.status` names the collision (`files[].shadows`) before they do.

### 5. Observability

- `wrapper.status` is the only writer of the Settings row `prevent.wrapper`: `installed` when every
  expected file holds the current block and every shim is present, `not installed` otherwise, with
  the paths and their sha256 before the change. There is **no stored settings key** for it — the shell
  files are the truth, and a stored copy would be a second opinion that can disagree.
- `doctor.report` gains one row, `wrapper`, whose reason is the same sentence the Settings row shows.
  It scores nothing: a wrapper that is not installed is a choice (ADR-0004), not a defect.
- The Agents screen reads `sessions.list` and prints `proxied` for `mode: "proxied"`, `direct`
  otherwise, with the daemon's missing-list degraded state when there is no socket. It does not
  infer the mode from a pid or from the environment.

## Consequences

- The terminal wrapper becomes a real control with a small, honest promise: a launch we can see and
  attribute. The masking proxy stays where ARCHITECTURE §13 puts it, in v0.3, and this ADR does not
  move it.
- One control now edits files outside the store, which is why the block is delimited, versioned and
  removable byte for byte, and why a fake home can prove it (T-234: install, `run`, remove, compare).
- `run` needs the daemon. A user who keeps no daemon gets a refusal with the command that fixes it,
  not a silently unmonitored session — the same posture as the app's degraded state.
- A daemon restart forgets which sessions are wrapped. That is the deliberate cost of not storing
  pids (§2), and the reason the marking is described as a run fact everywhere it appears.
- Two new IPC groups (`session.*`, `wrapper.*`) and one row in `doctor.report`; desktop.md §5 and the
  Settings row for `prevent.wrapper` point at this ADR.

## Alternatives considered

- **A full masking proxy now** — rejected: it is ARCHITECTURE §13's v0.3 work (keychain, digests,
  output rewriting), needs a decision of its own, and would leave the wrapper unbuilt until then.
- **A generated `claude` script earlier on PATH only, no shell function** — rejected: a script cannot
  replace the interactive command in a shell whose PATH the user controls, and desktop.md promises the
  function; the shim is kept for everything else.
- **Editing `.profile`/`.zprofile` for login shells** — rejected: more files, more restore surface, and
  a wrong guess silently changes what a login shell runs. The shim covers the gap without an edit.
- **Storing `prevent.wrapper = installed` in settings** — rejected: two sources of truth, and the one
  that can be stale is the one the user trusts.
- **Auto-starting the daemon from `run`** — rejected: two daemons over one store, and a lifetime the
  wrapper cannot own.

## What this does not decide

The masking proxy's behaviour (keychain access, keyed-digest substitution, what the agent sees in
place of a secret), `prevent.proxy.mode`, the config guard (`prevent.guard.mode`), macOS/Windows shell
coverage, or any rule change. Sessions that the daemon discovers on its own stay `direct`; promoting
them is the proxy's problem, not the wrapper's.
