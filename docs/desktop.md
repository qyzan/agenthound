# Desktop app

The app is how a person actually uses agenthound. The daemon is the part that watches;
the app is the part that answers "am I okay?", "what happened?", and "what do I do?"
without a terminal.

**Design stance:** the GUI is the default surface, not a wrapper around the CLI. Every
control writes through one typed settings schema, so the app, `agenthound config set`,
and the config file are three views of the same state — and there is no setting that
only exists if you click it.

Read with [`../ARCHITECTURE.md`](../ARCHITECTURE.md) §11 (shape) and §6 (execution
model, which the wizard and Overview surface).

---

## 1. Shell

| Piece | Choice | Constraint |
|---|---|---|
| Shell | Tauri 2, Rust core + system webview | no bundled browser; ~15 MB installer |
| Screens | React + TypeScript, static bundle | local assets only, strict CSP, no remote origin |
| IPC | unix socket `0600`, `SO_PEERCRED`, per-session token | the app is just another client (ARCHITECTURE §15) |
| Updates | signed release artifacts | the app never self-updates from a URL it chose |

The app has no privilege the daemon does not already have. It cannot read a file the
daemon will not read, cannot widen a sensor, and cannot display a secret value, because
no secret values exist in the store ([ADR-0002](adr/0002-metadata-only-digests.md)).

Single-instance: a second launch focuses the existing window. `agenthound://` deep
links open one incident or one settings tab, and are the only URL scheme the app
registers.

---

## 2. Screens

### 2.1 Overview

One screen that answers the daily question in under three seconds.

| Region | Shows |
|---|---|
| Verdict strip | `Protected` · `Watching, nothing suspicious` · `Needs attention` · `Coverage incomplete` |
| Posture | score (0–100) with the three cheapest fixes, linking into Doctor |
| Activity | agents running now, last session ended, last full scan |
| Latest incident | severity, five-line summary, *Open* |
| Health | sensor states, gap markers, dropped events, sink delivery status |

`Coverage incomplete` outranks `Protected`: an unscanned surface is never rendered as
safety. The verdict strip is the app's most important string, so it is decided by the
daemon, not by the UI.

### 2.2 Agents

Inventory as a table, grouped by family: version, install channel (npm, brew, vendor
script), config directory, credential file presence, declared endpoints, MCP servers,
last seen, and a `shadow` flag for anything that can execute commands and hold a key
without being on the allowlist.

Row actions: *Open config folder*, *View endpoint set*, *Allowlist*, *Investigate*.
Nothing here can uninstall or kill an agent.

### 2.3 Timeline

Episodes, newest first, each a collapsed row: time, agent, what was read (class, label,
digest prefix), where it went (domain, bytes out), tier and score. A row that recorded no such
pair (a config change) names the rule's title and the subject instead (T-179), and expanding it
shows the key the sensor recorded with its old → new value rather than a join of the incident's
own ids (T-189). Every other row expands to the read → socket → destination join with evidence
ids. Neither ever shows file contents or command lines.

Gap markers from suspend/resume ([ARCHITECTURE §6.8](../ARCHITECTURE.md#68-suspend-resume-and-missed-events))
appear inline and in the export, so a quiet period can be told apart from a blind one.

### 2.4 Incident

| Block | Contents |
|---|---|
| Summary | the canonical five lines (who / where / why / next / evidence count) |
| Why it fired | rule id, tier, score contribution, threshold crossed |
| Evidence | event ids with one-line descriptions, each expandable to metadata |
| Remediation | ordered checklist: rotate these key labels, remove this config delta, uninstall this install path — each a button or a copyable command |
| Allow | *Allow this destination* (the finding's origin) or *Allow this path*: opens one field for the **reason**, then `allowlist.add` stores the entry with the caller and the time. Shown only for D3/D4 findings — a D1 or D2 card never offers it, because those are not suppressible (§5 of [`detection-spec.md`](detection-spec.md)) |
| Export | copy-safe bundle (paths and hosts optional per the privacy toggle) |

Buttons are reversible actions (`open file`, `restore config`, `copy command`), never a
silent block: prevention stays opt-in ([ADR-0004](adr/0004-detection-first-prevention-opt-in.md)).
*Allow this destination* is one of them: it needs a reason before the button enables, it names the
entry it wrote in the card afterwards, and Settings → Monitoring lists every entry with its reason,
who added it and when, with a *Remove* that writes a removal rather than editing history.

### 2.5 Doctor

Capability matrix for this machine: what each sensor can see, what it cannot, why, and
the exact command or setting that would upgrade it. Exit-code equivalents are shown as
states, so a support conversation can quote "sensor-net: medium fidelity, polling" from
the screen.

### 2.6 Settings

See §3.

---

## 3. Settings

Grouped so that the common job (turn on an alert channel, add a project directory) never
requires scrolling past advanced options.

| Group | Control | Backing key |
|---|---|---|
| General | Start at login | `app.autostart` |
| | Language (EN / ID) | `app.locale` |
| | Theme (dark / light / system; default dark) | `app.theme` |
| | Tray resident, or launch on demand | `app.tray` |
| Monitoring | Watch home directory | `scope.home` |
| | Watch project roots | `scope.projects[]` |
| | Extra paths | `scope.extra[]` |
| | Sensitivity (Quiet / Balanced / Strict) | `detect.preset` |
| | Shadow agents (flag / ignore) | `detect.shadow_agents` |
| | Agent allowlist | `inventory.allow[]` |
| | Allowed destinations and paths: every `allowlist` entry with its reason, who added it and when, and a *Remove* that writes a removal row | store `allowlist`, never a config key — the list is decisions, not settings ([`detection-spec.md` §6.1](detection-spec.md)) |
| Fidelity | High-fidelity sensors | `sensors.high_fidelity` (privilege shown) |
| | Canary tokens, each labelled with what can see it: hook URLs without root; DNS/SNI or payload only with capture, proxy, or high-fidelity | `canary.tokens[]` |
| Alerts | Channels (add / edit / remove / test) | `alerts.sinks[]` |
| | Default privacy | `alerts.default_privacy` |
| | Digest window | `alerts.digest` |
| | Quiet hours | `alerts.quiet_hours` |
| | Dead-man heartbeat | `alerts.heartbeat_url` |
| Data | Retention per class | `storage.retention.*` |
| | Export folder | `storage.export_dir` |
| | Delete all data | `storage.reset` (typed confirmation) |
| Advanced | Rules channel (stable / beta / pinned) | `rules.channel` |
| | Config file (open in editor) | `app.config_path` |
| | Log level | `app.log_level` |
| | Cut the cord (`--no-egress`) | `alerts.no_egress` |
| Protection (v0.3) | Launch agents through the masking proxy | `prevent.proxy.mode` |
| | Terminal wrapper (installed / not installed) | `prevent.wrapper` — read-only, from `wrapper.status` ([ADR-0012](adr/0012-terminal-wrapper.md) §5): the shell files are the truth, there is no stored key |
| | Config guard (warn / block / off) | `prevent.guard.mode` |

`detect.preset` is a depth-and-permission profile, not a sensitivity slider
([ADR-0014](adr/0014-depth-and-permission-profiles.md)):

| Profile | What it watches | Privilege it may use |
|---|---|---|
| Quiet | config files and process start/exit; no secret reads and no network sampling | none |
| Balanced (default) | + secret-dir reads and session network sampling while an agent runs | none |
| Strict | + the kernel's own sources while an agent runs | `CAP_NET_ADMIN` for process events and `CAP_SYS_ADMIN` for who read a secret, only when the process already has them |

A profile is a ceiling: Strict without the capability falls back to Balanced's source and
Doctor says which one is in use. Quiet drops D3/D4 from the digest; D1/D2 still page.

### 3.1 Rules every control follows

1. **Effective value is always visible**, including when a config file, an environment
   variable, or a policy file overrides the app.
2. **One line of consequence** — "Quiet drops D3/D4 from the digest; D1/D2 still page."
3. **Validation before write**: the same schema the daemon loads, so an invalid value
   is rejected in the dialog rather than discovered at the next start.
4. **Restart-free**, except for sensors that genuinely need a restart, which say so and
   offer the button.
5. **Privilege is never requested silently**: high-fidelity shows the command and the
   reason, and stays `unavailable` until the user runs it.
6. **Destructive = typed confirmation** (delete all data, revoke canary), never a single
   ambiguous toggle.
7. **Privacy preview** on every remote channel: render the payload for a sample
   incident at the chosen level, so `minimal` vs `standard` stops being abstract.

### 3.2 Adding an alert channel

Four fields at most, in order: platform → secret (URL or token, stored `0600` or in the
keychain) → severity floor → privacy level. *Send test* posts a synthetic `critical`
and reports the per-sink result from `agenthound alerts test`. A failing channel is
saved but marked `misconfigured`, with the HTTP status shown once.

### 3.3 Channels: what the URL field really does

A webhook URL or bot token **is** a credential, so the field behaves like one:

- stored with mode `0600` or as a `keychain:` reference, never in plain text in the
  app's own storage;
- displayed masked after saving (`https://hooks.slack.com/…/T0••••`), with *Replace*
  rather than an editable value;
- redacted from logs, error strings, exported config, and screenshots the app takes
  for a support bundle;
- validated by a real *Send test* POST, not by a regex, and a channel that fails is
  saved but marked `misconfigured` with the HTTP status;
- shown next to a preview of the exact payload at that channel's privacy level, so
  "minimal" is a thing the user has seen rather than a word in a dropdown.

No URL is uploaded anywhere else: a channel is contacted only when an alert fires or
when the test button is pressed.

### 3.4 The proxy is not a toggle for the whole machine

"Use a proxy" means the **masking proxy** of
[ARCHITECTURE §13](../ARCHITECTURE.md#13-prevention-layer-opt-in-v03): it injects real
secret values into the agent at exec time and replaces them with
`<concealed: STRIPE_SECRET_KEY>` on the way back out. It wraps one launch, so the app
offers three things and no fourth:

| Control | What it does | What it does not do |
|---|---|---|
| *Launch through proxy* | starts a chosen agent (Claude Code, Codex, a terminal in the project dir) under the proxy | does not affect agents started elsewhere |
| *Install terminal wrapper* | adds a shell function/alias plus a PATH shim so `claude` resolves to `agenthound run -- claude`; shows *installed* state from the shell config it detects | does not edit a shell file the user did not confirm |
| *Config guard* (v0.3) | warns, or refuses to start an agent with a hijacked endpoint / `danger-full-access` | does not revert a config silently |

The Agents screen shows each running session as `proxied` or `direct`, so "did I
actually enable it?" is answered by observation, not memory. There is no system-wide
HTTP proxy and no CA installation, because both would mean inspecting every TLS
connection on the machine — an escalation this tool does not take.

### 3.5 First-run wizard

| Step | Content | Skippable |
|---|---|---|
| 1 | What it watches, what it never stores, what it never sends | no (it is the consent screen) |
| 2 | Scan: live counts, cancellable, `--full` available for a re-run | no (a scan is what makes the rest true) |
| 3 | Alert channel: one optional sink + *Send test* | yes |
| 4 | Summary: agents found, coverage limits, "monitoring now" | — |

No account, no email, no telemetry, no survey. Target: 60 seconds from launch to
monitoring, 2 s p95 for the scan it shows.

---

## 4. Tray

| Element | Behaviour |
|---|---|
| Icon | calm when idle; amber when a sensor is degraded or a sink is failing; red on an open critical |
| Badge | count of open critical/high incidents, cleared by acknowledging |
| Menu | *Open* · *Snooze 1 h* · *Pause monitoring* · *Cut the cord* · *Quit* |
| Pause | time-boxed (15 m / 1 h / 4 h), visibly reflected on the icon, auto-resumes |
| Quit | stops the app only; the daemon keeps running and says so in the confirmation |

Snooze and Pause are per incident or global, always with an end time; nothing produces
permanent silence that looks like health.

---

## 5. IPC surface

The app uses the same socket and the same methods the CLI does; no method exists only
for the GUI.

| Method | Purpose |
|---|---|
| `status.get` | verdict, posture, sensor health, gap markers |
| `agents.list` / `agents.get` | inventory rows, endpoints, MCP servers |
| `timeline.query` | episodes by time window, agent, tier |
| `incident.get` / `incident.ack` / `incident.snooze` | triage |
| `settings.get` / `settings.set` / `settings.reset` | the schema in §3 |
| `sinks.test` | per-sink synthetic alert |
| `scan.start` / `scan.cancel` | COLD pass, with progress events |
| `daemon.stop` | clean shutdown: the loop exits and removes its socket and token, as SIGTERM does |
| `export.bundle` | write a redacted bundle to a chosen path |
| `allowlist.add` / `allowlist.list` | allow a destination or path with a mandatory reason; list entries with their reason, caller and time |
| `snooze.add` / `snooze.list` | mute a rule or a project for 1–7 days with a reason; list the mutes still running with the moment they end |
| `events.subscribe` | push stream; replaces polling entirely |
| `sessions.list` | the sessions this daemon holds now, each `proxied` (launched by `agenthound run`) or `direct` ([ADR-0012](adr/0012-terminal-wrapper.md) §2) |
| `session.open` / `session.close` | the terminal wrapper records its launch, with the child's pid and family, and closes it on exit |
| `wrapper.status` / `wrapper.install` / `wrapper.remove` | the terminal wrapper's shell block and PATH shim: what is installed, install after confirmation, remove byte for byte (ADR-0012 §3–§4) |
| `hook.event` | the installed Claude/Codex hook hands the daemon its `PreToolUse` payload; answers `stored: false` rather than failing, so a hook never blocks a tool call |

Push, not poll: one subscription per window, server-side coalescing at 250 ms. A hidden
window drops its subscription, which is why the tray costs no wakeups.

The token is handed over as a file next to the socket, `<socket>.token`, written `0600` by the
daemon that bound the socket. It proves nothing the socket's mode does not, but it is what makes
`SO_PEERCRED` insufficient on its own: a process of ours that never read the file is refused.

The app speaks this surface through two shell commands (`daemon_status`, `daemon_request`); when
there is no socket it renders the degraded state with the reason, never a placeholder verdict.

---

## 6. Accessibility and language

- Full keyboard path: tray → open → list → incident → action, with a documented shortcut
  sheet (`?`).
- Focus always visible; severity conveyed by text and icon, not colour alone.
- Screen-reader labels on every control and on each timeline row's summary.
- 200 % zoom and 320 px-wide windows without clipped controls or hidden actions.
- One string catalogue, no concatenated sentences; EN and ID first, others by PR.

---

## 7. Performance budget

| State | PSS (whole shell) | CPU | Wakeups |
|---|---|---|---|
| Window open, idle | ≤ 215 MB | ≤ 1 % | push-only |
| Hidden window, tray alive | ≤ 200 MB | ~0 % | 0 |
| Tray disabled (launch on demand) | 0 MB closed | 0 | 0 |

The numbers are the shipped shell's measured footprint + 10 % ([ADR-0013](adr/0013-window-budget.md)).

The webview dominates; the daemon's own budget
([ARCHITECTURE §6.9](../ARCHITECTURE.md#69-budgets-and-enforcement)) is unaffected by
whether the app runs. `agenthound stats` reports both, and the app shows its own number
in Settings → Advanced so the cost is never hidden.

---

## 8. Failure states the app must render

| State | Screen behaviour |
|---|---|
| daemon not running | full-window notice with *Start monitoring*; never an empty timeline |
| daemon unresponsive | banner + last-known data marked stale with its timestamp |
| socket permission denied | explains ownership and the fix; no retry loop |
| database corrupt/rotated | banner, evidence limited to the in-memory window |
| rule bundle rejected | notice with the signature error and the last-good bundle date |
| sensor degraded | amber tray, Doctor entry, verdict capped at `Coverage incomplete` |
| sink misconfigured | per-channel badge in Settings, one-time toast, other channels untouched |
| clock jump / resume gap | inline gap marker on the timeline and in exports |

---

## 9. Packaging

| Platform | Artifact |
|---|---|
| Linux | `.deb`, `.rpm`, AppImage; tray via StatusNotifier, GNOME needs the extension noted in Doctor |
| macOS | notarized `.dmg`, `LSUIElement` tray app, launchd agent for the daemon |
| Windows (v1.0) | MSI, tray, per-user install |

The daemon ships inside the app bundle but remains runnable on its own: `agenthound up
--headless` on a server installs from the same signed archive, with no webview
dependency.

---

## 10. Test gates

| Test | Gate |
|---|---|
| wizard | fresh fake home → scan → skip channel → monitoring, in < 60 s |
| settings round-trip | set every key in the UI, read it back via `config show`; byte-identical |
| override display | env/config override → UI shows the effective value and its source |
| degraded render | kill the daemon mid-session → stale banner, no false `Protected` |
| gap render | simulated suspend → gap marker present in timeline and export |
| privacy preview | `minimal` preview contains no path, host, or key name |
| push-only | 10 min idle with a window open → zero polling requests in the socket log |
| memory | window open ≤ 215 MB, tray ≤ 200 MB PSS ([ADR-0013](adr/0013-window-budget.md)), closed-and-tray-disabled ≈ 0 |
| accessibility | keyboard-only walkthrough of triage; axe pass on all screens |
| deep link | `agenthound://incident/<id>` focuses the app and opens that incident |
| proxy state | fake shell with wrapper installed → Agents shows `proxied`; wrapper removed → `direct` |
| secret fields | saved webhook URL never appears in plain text in logs, exports, or test payloads |

---

## 11. Non-goals

- No remote or multi-machine view; no account, no sign-in, no sync.
- No secret viewer, no file browser, no prompt/response inspector.
- No one-click block/quarantine (prevention is opt-in and reversible).
- No plugin system, no custom dashboards, no widget marketplace.
- Not a replacement for the CLI: anything the app can do, a command can do.
