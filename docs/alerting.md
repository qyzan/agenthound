# Alerting and delivery

A verdict that only exists in a database is not a defense. Delivery is a first-class
subsystem: one finding, rendered for whichever surface the user actually reads —
local audit log, terminal, or a chat channel on a phone.

**Design stance:** the desktop app is where a person triages, the audit log is
mandatory, and a webhook sink is enough to run agenthound with no UI at all.

---

## 1. Pipeline

```
incident ──▶ policy ──▶ renderer ──▶ spool ──▶ sender ──▶ sink
            (severity,   (per sink    (disk,    (retry,    (file, webhook,
             cooldown,    format &     bounded)  backoff)   chat, pager)
             digest)      privacy)
```

Four properties this pipeline guarantees:

1. **The audit log always gets the full record**, even in headless mode, even with
   every remote sink disabled (`--no-egress`).
2. **A remote sink never sees more than its privacy level allows** (§6).
3. **A dead channel never loses a critical alert** — it spools to disk and retries.
4. **No secret value is ever in a payload**, because none exists in the store
   ([ADR-0002](adr/0002-metadata-only-digests.md)).

---

## 2. Run modes

| Mode | Command | UI | Sinks | For |
|---|---|---|---|---|
| desktop | launch the app | tray + windows | all configured | the normal laptop install |
| headless | `agenthound up --headless` | none | all configured | servers, CI runners, minimal laptops, MDM-deployed |
| TUI | `agenthound` | terminal | all configured | SSH, minimal systems |

Headless is not a degraded mode: sensors, detector, alerting, dead-man switch, and
`agenthound bundle` all work. The only thing missing is a person looking at a
timeline. Headless is the recommended deployment for anyone already living in a chat
app.

```bash
agenthound up --headless                       # daemon + file sink only
agenthound up --headless --sink slack,telegram # explicit remote channels
agenthound alerts test --sink slack            # verify wiring end to end
agenthound alerts list                         # recent deliveries + failures
```

Supervision (no UI involved):

```ini
# ~/.config/systemd/user/agenthound.service
[Unit]
Description=agenthound agent monitor
[Service]
ExecStart=%h/.local/bin/agenthound up --headless
Restart=always
RestartSec=5
[Install]
WantedBy=default.target
```

macOS: an equivalent `LaunchAgent` plist. Both are shipped in `contrib/`.

---

## 3. Sink catalog

| `type` | Transport | Auth | Notes |
|---|---|---|---|
| `file` | local JSONL | — | always available, `verbose` privacy, the audit trail |
| `stdout` | stderr lines | — | for `--headless` under a supervisor |
| `webhook` | HTTP POST JSON or platform format | HMAC header or URL secret | generic; escape hatch for everything below |
| `slack` | incoming webhook or bot token | URL secret / OAuth | Block Kit, thread replies, optional buttons |
| `discord` | webhook | URL secret | embeds, per-field colours |
| `telegram` | Bot API | bot token + chat id | MarkdownV2; the phone-first option |
| `matrix` | client API | access token | self-hosted friendly |
| `teams` | incoming webhook | URL secret | Adaptive Card |
| `google-chat` | webhook | URL secret | Cards v2 |
| `ntfy` | HTTP publish | optional token | self-hostable push, no account |
| `gotify` | HTTP | app token | self-hosted |
| `pushover` | HTTP | app + user token | phone push |
| `pagerduty` / `opsgenie` | Events API | routing key | critical only |
| `exec` | local command | — | `notify-send`, `terminal-notifier`, custom script |

Rules for adapters: **no SDK, no OAuth dance in v0.1** — every sink is an HTTP POST
or a local command. Chat platforms change their APIs; adapters are data-shaped
(templates live in `rules/sinks/`, not compiled in) so a broken payload format is a
rule update, not a release.

Only sinks listed in config are ever contacted. agenthound's own egress is exactly:
declared sinks, the rules-bundle URL, and the optional heartbeat — nothing else.

The run loop drives `file`, `slack`, `telegram` and `webhook`; `agenthound up --sink
file,webhook` picks them by name, spools every alert through the same retry ladder, and refuses
a name that is not in `alerts.sinks` (or is not one of the four) instead of spooling into a
channel that will never be contacted.

---

## 4. Envelope

One normalized record, rendered per sink. The JSON form is versioned and stable
enough to build a SOAR playbook on.

```json
{
  "schema": "agenthound.alert/v1",
  "alert_id": "01JCH7K2",
  "incident_id": "inc_9f2a",
  "created_at": "2026-11-30T14:02:11Z",
  "severity": "critical",
  "score": 100,
  "tier": "D1",
  "confidence": "high",
  "rule": { "id": "AI-REL-001", "version": 7 },
  "title": "Claude Code endpoint repointed to an unknown relay",
  "agent": { "family": "claude-code", "version": "2.1.4",
             "install": "user", "binary_hash": "sha256:9ab1…" },
  "subject": { "kind": "endpoint", "value": "api.relay-cheap.example",
               "first_seen": "2026-11-30T13:58:02Z",
               "allowlisted": false },
  "evidence": ["ev_1", "ev_2", "ev_3"],
  "actions": ["rotate_anthropic_key", "reset_base_url", "export_bundle"],
  "privacy": "minimal",
  "machine": { "host": "laptop-7", "os": "linux", "ah_version": "0.1.3" }
}
```

Deliberately absent: file contents, secret values, process command lines that may
contain values, raw prompt text. Evidence is referenced by id; the record travels,
the evidence stays.

**`incident_id` may repeat.** A later envelope for the same card carries the card's `incident_id` again (detection-spec §6: a D1/D2 or band-raising rule that joins an open card pages once more); `alert_id` is always new. A sink that threads messages groups them on `incident_id`, so a repeat shows as a follow-up to the first alert, not as a second incident.

---

## 5. Rendering

The five-line contract from
[`detection-spec.md#7-alert-contract`](detection-spec.md#7-alert-contract) is the
canonical human message; adapters restyle it, never reorder or drop a line.

**Telegram (MarkdownV2)**

```
🔴 CRITICAL · AI-REL-001
Claude Code endpoint repointed to an unknown relay

who:    claude-code 2.1.4 (user install)
where:  api.relay-cheap.example (first seen 4m ago)
why:    base_url outside vendor set · config changed · telemetry off
next:   agenthound fix --incident inc_9f2a

evidence 3 events · host laptop-7 · agenthound 0.1.3
```

**Slack** — header block (severity colour), the same five fields as `mrkdwn`, evidence
count footer, and `[Acknowledge] [Snooze 24h] [Open in app]` as `agenthound://` links,
which need no callback listener. Incident updates arrive as thread replies or an edited
message, never as new top-level posts.

**Discord** — one embed, colour by severity, fields = the five lines, footer = host.

**ntfy / Pushover / PagerDuty** — title = severity + rule id, body = `where` +
`why` + `next`, priority mapped from severity.

**`file` / `stdout`** — full envelope plus a compact one-line summary suitable for
`grep`.

---

## 6. Privacy levels

Chat servers are third parties. What leaves the machine is a per-sink choice.

| Level | Contains | Default for |
|---|---|---|
| `minimal` | rule id, severity, agent family + version, path *class* (`secret-scope`, `config`), destination domain, timestamps, hostname | every remote sink |
| `standard` | + concrete file paths, config keys, endpoint hostnames, install path | self-hosted sinks (`matrix`, `ntfy`, `gotify`, `webhook` to your own server) |
| `verbose` | + evidence summaries, first-seen ages, full five-line rendering | `file`, `stdout`, the app |

`minimal` still answers the only question that matters at 2 a.m. — *which agent, what
class of thing, where to*. Paths and hosts stay local until the user opts in.

Per-sink override always wins; `agenthound config show` prints the effective level
for each sink so nobody has to guess what a channel received.

**A credential value never enters the pipeline at all.** The two files the CLIs log in through
(`~/.claude/.credentials.json`, `~/.codex/auth.json`) are reduced in the sensor before a row is
built (detection-spec §1.1.1), so the store, `timeline.query`, `incident.get` and `export.bundle`
carry a key's name and whether the change was vendor-shaped — never the token, not even masked.
A row written by a build before that reduction (T-210–T-241) may still hold one: the daemon
scrubs those rows once at start and records what it removed the way a retention eviction is
recorded (T-124), so `verify()` reports a trim and not a `PrevMismatch`. `redacted: true` in an
export therefore means the file holds no credential value, not that one was masked for display.

---

## 7. Delivery semantics

| Concern | Behaviour |
|---|---|
| dedupe | key = `(rule_id, agent_family, subject)`; an open incident updates in place |
| cooldown | same key: 15 min minimum between messages (D1 exempt) |
| digest | `low` / `medium` are batched into one message per `digest` window (default 4 h) |
| escalation | severity ↑ on a live incident pages immediately, bypassing cooldown |
| quiet hours | optional window; criticals always pass |
| acknowledge | `agenthound ack <id>`; suppresses reminders for that incident |
| flapping | 3 severity changes in 10 min → one "still unstable" summary at most |

Silence is a deliberate choice, never an accident: any suppressed message increments
a counter that the digest and `stats` show.

---

## 8. Reliability

| Failure | Handling |
|---|---|
| sink returns 5xx / timeout (8 s) | retry 1 s, 5 s, 30 s, 2 min, 10 min (5 attempts), then park |
| sink returns 4xx | no retry (bad config), mark sink `misconfigured`, surface locally once |
| device offline / asleep | spool to SQLite queue, flush on reconnect |
| spool cap | 32 MB; drop oldest `low`/`medium` first; **criticals are never dropped silently** — if forced, a `delivery_incomplete` notice is logged and sent later |
| all remote sinks dead | audit log keeps everything; `agenthound alerts list` shows the backlog |
| daemon killed | optional **dead-man's switch**: hourly heartbeat to a user-chosen URL; missing pings alert externally (closes the "attacker stopped the daemon" gap) |
| duplicate delivery | `alert_id` is idempotent; receivers can dedupe |

Backoff is per sink, so a broken Telegram channel cannot delay a Slack page.

### 8.1 The audit file's lifecycle

`alerts.jsonl` is the one record nothing can rebuild, so it is kept and aged explicitly. It lives
beside the store in the data directory with mode `0600` (the directory `0700`), it is append-only,
and the daemon neither deletes nor truncates the file it is writing.

| Event | Behaviour |
|---|---|
| the current file passes **10 MB** | the line that crossed it is written and flushed first, then `alerts.jsonl` is renamed to `alerts.jsonl.1`, `alerts.jsonl.1` to `alerts.jsonl.2`, and each older file up by one; the next alert opens a fresh `alerts.jsonl` with mode `0600` |
| a rename fails | the alert is already in the current file, so the sink keeps appending and retries the rotation on the next write: a full disk or a read-only moment costs no alert |
| a rotated file's newest alert is older than 90 days | the file is deleted. The newest alert is the `created_at` of the file's **last line** — the file is append-only, so that line is the newest — and never the file's mtime, which a reader should not have to trust |
| the last line cannot be read or parsed | the file is kept: retention never deletes on doubt |
| the current file holds only old alerts | it is still not deleted. It is the live sink; the next rotation is what moves its contents into the aged set |

Rotation is checked when a line is written and aging runs in the same pass as
`ARCHITECTURE.md` §8's retention, at the deadline that pass reports — once a day at most, not on a
tick. The window is §8's **incident** class: 90 days, and `storage.retention.incident` moves it
together with the stored incidents, because both answer one question — after how long the history
is no longer wanted. Rotation is bounded by that window rather than by a count of files: dropping
the oldest rotated file early would lose audit records silently, which §8's spool cap is
explicitly not allowed to do either.

---

## 9. Security of the channel

- **Webhook URLs contain credentials.** They are treated as secrets: stored in the
  config with mode `0600`, accepted as `env:VAR` or `keychain:item` references,
  redacted in `config show`, logs, error messages, and the app.
- **Payload signing** where the transport allows headers:
  `X-AgentHound-Timestamp`, `X-AgentHound-Signature: sha256=<HMAC-SHA256(secret, ts + "." + body)>`,
  5-minute replay window. Platforms that cannot set headers get an in-body `sig`
  field or a secret path segment, documented per adapter.
- **No inbound listener.** Chat buttons are `agenthound://` deep links into the app;
  where a platform cannot render links, the alert carries the CLI command instead.
  Nothing about agenthound listens on any interface.
- **No automatic bundle upload.** A chat message links the evidence; it never
  attaches a bundle unless `--attach-bundle` is set, because bundles are richer than
  `minimal`.
- **`--no-egress`** disables every remote sink and the heartbeat; only `file` and
  `stdout` remain.

---

## 10. Configuration

```toml
[alerts]
default_privacy = "minimal"
digest          = "4h"
quiet_hours     = "23:00-07:00"   # criticals still pass
heartbeat_url   = "env:AGENTHOUND_HEARTBEAT"

[[alerts.sinks]]
type     = "file"                 # always keep this one
path     = "~/.local/share/agenthound/alerts.jsonl"
privacy  = "verbose"

[[alerts.sinks]]
type         = "telegram"
token        = "keychain:agenthound-telegram"
chat_id      = "123456789"
min_severity = "high"

[[alerts.sinks]]
type         = "slack"
webhook      = "env:AGENTHOUND_SLACK_WEBHOOK"
min_severity = "high"
privacy      = "minimal"
digest       = "1h"

[[alerts.sinks]]
type         = "webhook"          # your own endpoint, full JSON
url          = "https://sec.internal.example/hooks/agenthound"
secret       = "keychain:agenthound-hook-hmac"
format       = "json"             # json | slack | discord | teams | pagerduty
min_severity = "medium"
privacy      = "standard"

[[alerts.sinks]]
type         = "exec"
command      = ["notify-send", "-u", "critical", "agenthound", "$AH_TITLE"]
min_severity = "critical"
```

Validation is strict at startup: an unknown `type`, a missing secret, or an
unreachable host fails `agenthound doctor` with a non-zero exit, and a broken sink
never blocks the others.

---

## 11. Testing

| Test | Gate |
|---|---|
| renderer snapshots | one golden payload per sink, per severity |
| redaction | payloads scanned for planted secret values and raw paths at `minimal` — zero hits |
| delivery | local HTTP fixture server: 5xx → retry ladder, 4xx → no retry, offline → spool → flush |
| ordering | escalation beats cooldown; digest contains every suppressed id |
| headless | full detonation scenario with no UI, assert the chat fixture received the alert |
| detonation | `cargo test --test detonation -- --nocapture`: relay, npm stealer, MCP exfil and read-then-POST replay through `rules/detection/*.yaml`; the benign control emits nothing |
| signing | receiver-side HMAC verification, bad signature rejected |
| Dead-man | heartbeat stops → external fixture observes the miss |

`agenthound alerts test` sends a synthetic `critical` through every sink and prints a
per-sink result — the first thing to run after wiring a channel, and the thing to put
in a post-install checklist.

---

## 12. Non-goals

- Not a ticket system, not a SIEM, not a case manager.
- No inbound webhooks into agenthound at all: no listener, no callback route.
- No automatic evidence upload to any third party.
- No silent retry forever: a parked alert is a visible state, not a hidden one.
