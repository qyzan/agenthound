# Detection specification

Normative spec for the event model, the rule language, sequence semantics, scoring,
and calibration. If an implementation disagrees with this document, the document is
right.

Companions: [`../ARCHITECTURE.md`](../ARCHITECTURE.md),
[`threat-model.md`](threat-model.md), [`inventory.md`](inventory.md).

---

## 1. Event envelope

All sensors emit one JSON object per event. Fields are additive; consumers ignore
unknown keys.

```json
{
  "id": "01JCH8Z3K4",
  "prev": "01JCH8Z3K3",
  "ts": "2026-11-30T12:04:11.482Z",
  "mono": 918234112,
  "kind": "file.read",
  "sensor": "file",
  "fidelity": "medium",
  "proc": {
    "pid": 4242, "ppid": 4100,
    "exe": "/usr/bin/node",
    "image_sha256": "3f9a…",
    "cmdline": ["node", "./node_modules/.bin/vite"],
    "cwd": "/home/u/acme",
    "lineage": ["zsh", "claude", "node"],
    "agent": { "family": "claude-code", "version": "2.1.292", "surface": "cli" }
  },
  "path": "/home/u/acme/.env",
  "class": "secret.env",
  "secret_refs": [{ "label": "STRIPE_SECRET_KEY", "len": 107, "digest": "9f2c…" }],
  "bytes": 812
}
```

Rules:

- `id` + `prev` form a hash chain: `id = H(prev ‖ canonical_json(event_without_id))`.
  A break is itself an event (`log.tamper`).
- `mono` is monotonic and authoritative for ordering; `ts` is for humans.
- `lineage` is the executable basenames from init downward; unknown parents are `"?"`.
- `digest` is HMAC-SHA256(salt, value) with a per-install salt. Same secret links
  locally; nothing is reversible or comparable across machines.
- `class` comes from `inventory` path classification. Unknown paths are `other`.

### 1.1 Event kinds

| Kind | Key fields | Emitted by |
|---|---|---|
| `agent.discovered` | `family`, `path`, `evidence[]`, `confidence` | inventory |
| `agent.updated` | `family`, `from`, `to` | inventory |
| `agent.removed` | `family`, `path` | inventory |
| `proc.exec` | `proc`, `argv`, `env_keys[]` (names only) | process |
| `proc.exit` | `pid`, `code`, `runtime_ms` | process |
| `file.read` | `path`, `class`, `secret_refs[]`, `bytes` | file |
| `file.write` | `path`, `class`, `bytes`, `mode` | file |
| `net.connect` | `dst.ip`, `dst.port`, `dst.sni|null` | net |
| `net.egress` | `dst`, `bytes_out`, `bytes_in`, `duration_ms` | net |
| `dns.query` | `name`, `qtype`, `resolver` | net |
| `config.change` | `file`, `delta[{key, old, new}]`, `keys[]`, `new_value` — reduced for the two credential files, §1.1.1 | config |
| `credential.access` | `path`, `class`, `proc` | credential |
| `pkg.install` | `manager`, `name`, `version`, `scripts[]` | package |
| `pkg.script` | `manager`, `name`, `hook`, `pid` | package |
| `hook.tool_use` | `tool`, `input_digest`, `paths[]`, `urls[]` (hosts only) | hooks |
| `canary.touch` | `canary_id`, `where`, `channel` (`file`/`dns`/`sni`/`payload`) | canary, net |
| `log.tamper` | `expected_prev`, `found_prev`, `row` | storage |
| `allowlist.add` | `entry_kind` (`destination`/`path`), `value`, `reason`, `who` | daemon, on `allowlist.add` (§6.1) |

#### 1.1.1 A `config.change` on a credential file carries no value

`~/.claude/.credentials.json` and `~/.codex/auth.json` hold the CLI's own login, so every token
refresh is a write to a file the config sensor watches (T-210), and the ordinary row above would
put the token itself in `old`/`new`/`new_value` — and from there into `events.db`, the timeline,
`incident.get` and `export.bundle` (audit 2026-12-06 NEW-14). For these two files only, the row
carries no value at all:

| Field | Value |
|---|---|
| `file` | the watched path, `~`-folded like every `config.change` |
| `keys` | the leaf names that changed (`claudeAiOauth.accessToken`, `tokens.id_token`, …) |
| `changed` | `true` |
| `delta` | one entry per key: `{key, origin}` for an endpoint key, `{key, vendor_shaped}` for a credential key |
| `old`, `new`, `new_value` | never written; the writer refuses them for these two files |

Both reduced values are derived in the sensor, before the row exists, so no later stage ever holds
the document:

- **`origin`** is the value's origin — scheme + host + port, case-folded, no path and no query, the
  same comparison §3.2 uses for `allowlist.vendor_endpoints`. It is what branch 1 of AI-REL-002
  compares, and it is why a token carried in a query string reaches no store.
- **`vendor_shaped`** is the `bool` branch 2 asks for (§3.2): the value carries a mark a vendor's own
  token carries, or it does not. The value itself is never kept to answer it later.

### 1.2 Redaction invariant

The writer asserts, for every field, that no stored string equals any known secret
value from the secret registry. Violations abort the write and emit
`internal.redaction_failure`. This is enforced in one place — the storage writer —
not scattered across sensors.

---

## 2. Correlation model

```
session  := (agent family, pid subtree, start..end)
episode  := contiguous activity inside a session, closed by idle > 90 s
```

An episode carries: reads (secret classes, digests), writes (paths, scopes), egress
(sni, bytes, first-seen flag), config deltas, markers (canary, IOC, untrusted
content). Detectors never see file contents.

**First-seen** is computed against a 30-day per-host destination table, with a
minimum observation period of 7 days before "first seen" can fire (otherwise every
domain is new on day one).

**Attribution rule:** an event belongs to a session if its process lineage contains
a known agent binary resolved by inventory, or if its parent chain contains a process
that the session already owns. Ambiguous ownership is recorded as `unattributed` and
never counted toward an incident.

**Sampling coverage is part of the rule.** A `net.egress` event only exists if a sample
observed the socket while it was open, so attribution probability for a connection of
duration `D` is ≈ `D / interval`. Measured on Linux without root (spike S1, n=100 per
config): 2 s sampling saw 22–25 %, 500 ms saw 78–79 %, 250 ms over the agent's pid set
saw 91–99 %. Consequences: the interval is 250 ms in the WARM state, scanning is
restricted to the session's process tree, lineage is maintained from process events
(not a per-tick `/proc` walk), and a read followed by *no observed* egress is a
coverage gap, never a clean bill of health.

---

## 3. Rule language

**Withdrawn for the shipping rules (ADR-0008, accepted 2026-12-04).** A rule is a Rust detector
plus its data in `rules/detection/<id>.toml`; §3.1–§3.4 describe the shapes a detector
implements, not an authoring format. The IDs, tiers and scores below remain the contract (§3.7).

### 3.1 Grammar (informal)

```
rule      = id, title, tier, severity, on, [match | steps], [within], [group_by],
            [suppress_if], score, [why], [references]
title     = text, or one per any_of branch of a multi-branch rule (§3.2)
tier      = D1 | D2 | D3 | D4
on        = "event" | "sequence" | "schedule"
match     = map of field → predicate
predicate = scalar | list | {gt|lt|gte|lte|startswith|matches|in|not_in|exists}
steps     = ordered list; a step may be `absent: true` to require it did NOT occur
```

Field paths are dotted and resolve against the event or episode
(`proc.lineage`, `dst.sni`, `class`, `egress.bytes_out`).
`allowlist.*` refers to the shipped lists (`vendor_endpoints`, `agent_endpoints`,
`registry_hosts`).

### 3.2 Event rule

```yaml
id: AI-REL-001
titles:                                   # one per branch: the finding names what happened
  endpoint: AI CLI endpoint redirected away from the vendor
  sandbox: Agent sandbox switched off
  telemetry: Agent telemetry silenced
tier: D2
severity: critical
on: event
match:
  kind: config.change
  any_of:
    # endpoint branch
    - file: ["~/.codex/config.toml", "~/.claude/settings.json", "~/.cursor/*.json"]
      keys: ["base_url", "ANTHROPIC_BASE_URL", "OPENAI_BASE_URL", "OPENAI_API_BASE"]
      new_value_not_in: allowlist.vendor_endpoints
    # sandbox branch
    - file: ["~/.codex/config.toml"]
      key: sandbox_mode
      new_value: "danger-full-access"
    # telemetry branch
    - keys: ["DISABLE_TELEMETRY", "DISABLE_ERROR_REPORTING"]
      new_value_in: [1, "1", true, "true"]
score: 82
why: |
  Relay services repoint the CLI at their own servers, disable the sandbox, and
  silence telemetry so the vendor sees nothing.
references: [symantec-2026-10-29]
```

**One title per branch.** The three `any_of` branches are three different things happening on the
machine, so one `title` cannot be honest about all of them: a Codex `sandbox_mode` changed to
`danger-full-access` was shown as *AI CLI endpoint redirected away from the vendor*, over a diff
that names the sandbox, and the same title went out in the alert envelope and stood as the title in
Activity, the Home hero and the Incident screen. The title therefore follows the branch that fired:
**AI CLI endpoint redirected away from the vendor** for the endpoint branch, **Agent sandbox switched
off** for the sandbox branch, **Agent telemetry silenced** for the telemetry branch. `why`, `do_next`
and the remediation steps already followed the branch; the title was the last part that did not.
A rule with one branch keeps a single `title`, and a branch that fires carries only its own title —
never a list of them.

#### AI-REL-002 — the same write on the credential file

AI-REL-002 is §3.2's shape on the file the CLI authenticates from instead of the settings the user
reads (a relay has to hand the CLI its own endpoint *and* its own token). It reads the reduced rows
of §1.1.1: **branch 1** compares `delta[].origin` against the vendor endpoints — a credential file
has no vendor endpoint to allow, so any other origin is a repoint — and **branch 2** is decided by
`delta[].vendor_shaped`.

**Vendor-shaped** is true for a credential value that carries one of the marks the rule lists
(`sk-ant-`, `sk-proj-`) **or** one of the shapes a shipped family writes itself:

| Family | Shape |
|---|---|
| Claude Code, OAuth login | `sk-ant-oat…` / `sk-ant-ort…` — its access and refresh tokens keep the `sk-ant-` mark |
| Codex, ChatGPT login | a JWT (three base64url parts) whose payload's `iss` is OpenAI's auth host, and the refresh token stored next to it (`tokens.refresh_token`) |

A JWT is not a relay for being opaque: it is the vendor's own login format, and its `iss` is what
names the issuer. That claim is read only to compare the host — it is never stored, and neither is
the token around it. A value that matches neither the marks nor a family shape is what a relay's
token looks like, and that is the finding.

**A write the owning family's session contains is a rotation, not a finding.** `claude` and `codex`
refresh their own tokens as a matter of course; when §2's session attributes the write to that
family, it is silent. A write from outside any session of the family, a shape no family writes, or
an origin off the vendor list is AI-REL-002.

**One write is at most one finding.** A refresh rewrites the access token, the id token and the
refresh token in one go; the row is one event, so the rule yields one finding per write, however
many of its keys fail the shape test (NEW-16 fired two criticals for one refresh).

### 3.3 Sequence rule

```yaml
id: AI-EXF-014
title: Agent read secrets, then uploaded to a first-seen endpoint
tier: D3
severity: high
on: sequence
steps:
  - kind: file.read
    where: { class: ["secret.env", "secret.cloud", "secret.ssh", "agent.credentials"] }
  - kind: net.egress
    where: { bytes_out: { gt: 4096 }, dst_first_seen: true }
within: 120s
group_by: session
suppress_if: egress.sni in allowlist.agent_endpoints
score: 78
```

The `net.egress` step requires an attributable pid (§2 sampling coverage). A secret
read with no observed egress may be a miss, and the UI must not present it as "no
egress happened": that is the difference between evidence and absence of evidence.

Semantics:

- Steps match **in order**, inside one `group_by` key, within `within` of the first
  step. Interleaved unrelated events do not break a sequence.
- A step may repeat (`kind: net.egress, repeat: true`) to accumulate.
- `absent: true` steps are negative requirements evaluated at window close.
- One episode can satisfy a rule once; re-arming requires the window to close.
- Matching is stateful and lives in the correlator (single-threaded per session), so
  ordering is deterministic and there are no locks.

### 3.4 Schedule rule

For slow signals: `on: schedule` with `every: 6h`, evaluating aggregates
("agent family X used ≥2 keys", "credential file mode drifted"). Emits at most one
finding per period.

### 3.5 Canary rule (D1)

The canary is the only check that can be *certain* without a heuristic, but certainty
depends on **where** the marker is observed. A no-root install sees `ip:port` — not names,
not bodies — so every branch of the rule is gated by visibility and says so.

```yaml
id: AI-CAN-001
title: Canary token left the machine
tier: D1
severity: critical
on: event
match:
  any_of:
    - kind: dns.query
      name: { canary_label: true }              # <marker>.exfil.example
      requires_name_visibility: true            # packet capture / eBPF only
    - kind: net.connect
      dst.sni: { canary_label: true }           # <marker>.t.example
      requires_name_visibility: true
    - kind: net.egress
      payload_contains: canary                  # plaintext only
      requires_plaintext: true
score: 100
why: |
  The marker is a random 128-bit label that exists only in a planted decoy. Seeing it
  anywhere on the wire is proof of egress, not inference.
```

`canary_label` is the one canary-specific predicate: it matches a DNS label or an SNI
hostname component against the canary registry. `requires_plaintext` is a gate, not a
field read — the branch is eligible only when a sensor reports that it can see
plaintext.

#### Where the marker can actually be seen

**No-root polling sees IPs, not names.** `/proc/net/tcp` gives `ip:port`; DNS names and
SNI require capture (`CAP_NET_RAW`/`CAP_BPF`), the proxy, or a hook that reports the URL.
A plain laptop install therefore catches canaries through hooks (AI-CAN-002, D2) and the
read→egress correlation (AI-EXF-014, D3), and earns D1 only once name or plaintext
visibility is enabled. Claiming otherwise is the overclaim this section exists to prevent.

| Observation | Visible without root? | Proves |
|---|---|---|
| canary file read (`canary.touch`, `channel: file`) | yes — file watch | intent, *not* egress |
| marker in a URL the agent requested (`hook.tool_use`) | yes — hooks are unprivileged | attempted exfil; **D2, not D1** (AI-CAN-002) |
| marker as a DNS label (`dns.query`) | no — needs packet capture / eBPF | egress to that name |
| marker in the SNI hostname (`net.connect`) | no — needs packet capture / eBPF | egress to that name |
| marker inside a request body/header | no | nothing, until plaintext is visible |
| marker in payload under plaintext | proxy (`run --`) or high-fidelity (uprobe `SSL_write`, ES `SSL*`) | egress of that exact value |

Semantics:

- **A read is not a leak.** `canary.touch` from a file read raises the session to HOT
  and arms AI-CAN-001; it does not score 100 and does not page on its own. A read
  followed by egress to a first-seen host is AI-EXF-014 (D3, 78), not D1.
- **A hit is a name or an observed value, never an inference.** `confidence: certain`
  requires the marker to have been observed on the wire — a DNS label, an SNI
  hostname, or plaintext bytes. Nothing else may render as D1.
- **The registry is local.** The marker lives in memory and in the canary registry, is
  matched against observed names/bytes, and is never written to the event store or an
  export ([ADR-0002](adr/0002-metadata-only-digests.md)). `canary.touch` stores the id
  and the channel, never the marker.
- **What the default profile cannot see.** A decoy value pasted into a TLS request
  body to an ordinary-looking host produces no D1 finding, because the bytes are
  encrypted and polling cannot read them. That is a documented blind spot, covered only
  by the D3 correlation and by opt-in plaintext visibility.
- **Alert rendering.** The five-line contract prints the name that carried the marker
  and the channel (`dns` / `sni` / `payload`), so the user can tell a DNS exfil from a
  body match.

### 3.6 Hook-URL canary attempt (D2, AI-CAN-002)

The no-root counterpart. A hook reports the tool call, including the URL the agent asked
for, before any packet is observable:

```yaml
id: AI-CAN-002
title: Agent requested a URL carrying a canary marker
tier: D2
severity: high
on: event
match:
  kind: hook.tool_use
  urls: { canary_label: true }        # host or subdomain label
score: 85
why: |
  The marker exists only in a decoy, so the agent learned it and tried to send it. The
  request may never leave the machine, which is why this is D2 and not D1.
```

Semantics:

- Fires once per `(session, canary)`; a second attempt is evidence, not a second alert.
- If egress to the same host is later observed **and** names or plaintext are visible, the
  incident is upgraded to AI-CAN-001; otherwise it stays D2 and the remediation is
  "revoke the canary, rotate the decoy's keys".
- `urls[]` carries hosts only — no paths, no query strings, so nothing value-shaped can
  reach the store.
- Positive and negative fixtures are required before this rule ships (backlog T-034).

#### What actually arrives (spike S2, T-091 live capture)

Captured on Linux from Claude Code 2.1.278 and Codex 0.174.0, with command hooks registered
in a throwaway project (Claude: `--settings`; Codex: inline `-c hooks.*` plus
`--dangerously-bypass-hook-trust`, so no `CODEX_HOME` and no credential file is touched).
`cargo run -p xtask -- spike hooks --out tests/fixtures/hooks/` repeats both runs and writes
the redacted payloads and the field table (`tests/fixtures/hooks/README.md`):

| Event | Claude Code 2.1.278 | Codex 0.174.0 |
|---|---|---|
| `SessionStart` | `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `source` | above plus `model`, `permission_mode` |
| `UserPromptSubmit` | above plus `prompt_id`, `permission_mode`, `prompt` | `session_id`, `transcript_path`, `cwd`, `hook_event_name`, `model`, `permission_mode`, `prompt`, `turn_id` |
| `PreToolUse` | above minus `prompt`, plus `tool_name`, `tool_input`, `tool_use_id` | same set, plus `model`, `turn_id` |
| `PostToolUse` | `PreToolUse`'s fields plus `tool_response`, `duration_ms` | `PreToolUse`'s fields plus `tool_response` (no `duration_ms`) |
| `SessionEnd` | `session_id`, `transcript_path`, `cwd`, `prompt_id`, `reason` | `session_id`, `transcript_path`, `cwd`, `reason` |

Confirmed live, not from the docs:

- `PreToolUse` for `WebFetch` carries `tool_input {url, prompt}` — the host is there before
the packet exists. `offset` is absent in 2.1.278 and appears from 2.1.290.
- `PreToolUse` for `Bash` carries `tool_input {command, description}` in Claude and
`{command}` in Codex; the URL is text inside `command` — extractable, but not structured, and
it can hide behind variables or base64. Codex reports `apply_patch` the same way, with the
whole `*** Begin Patch` text in `tool_input.command`, so a file path is text too.
- Codex rides `model` and `turn_id` on every tool event and has no `prompt_id`; its
`tool_response` is a bare string, while Claude's is an object with `stdout`/`stderr`/…
- `PostToolUse` also carries the tool's output (`tool_response`) and, in Claude, the tool's own
`duration_ms`. That is useful evidence, but it costs a second invocation per tool call, so
AI-CAN-002 and `hook.health` read `PreToolUse` only.
- Claude routes its own tool discovery (`ToolSearch`) through the same hook, so a detector must
tolerate tool names it does not model.
- Hook cost: Claude 9 invocations at 6.3–9.5 ms (median 6.9), Codex 7 invocations at
6.2–8.1 ms (median 7.3), process spawn included — well under the 500 ms budget.

**The fail-open hole is the real risk.** A command hook that exits non-zero, times out, or
is missing is a *non-blocking* error: the tool call proceeds and only a transcript notice
records it (`onFailure: "block"` is opt-in from Claude 2.1.295; Codex instead blocks only on
exit code 2 with a reason on stderr). This is now measured, not inferred, in **both** agents:
with the hook exiting 1 and with the hook path missing, the shell tool still ran and the
session reported the command's output. So AI-CAN-002 exists only while this hook is
installed, executable, fast and trusted; `--bare`, a revoked project trust, or a vendor
schema change removes the signal silently. Nothing else in the default profile observes the
URL, which makes a dead hook **no detection, not weak detection**. The app must therefore
track hook health per agent (age of the last `hook.tool_use`) and show "hook not firing",
never "no canary found".

**Codex** is narrower in reach, not in schema: its hooks cover `Bash`, `apply_patch` and MCP
tools (all confirmed live in the table above), while hosted tools such as `WebSearch` do not
pass through the local tool-hook path. AI-CAN-002 covers Codex only for shell-visible
fetches; a hosted fetch is invisible and must be rendered as coverage, not patched with more
regex.

### 3.7 Rule status

One place that answers "is this rule specified?", so a rule ID can never float around
unowned.

| Rule | Tier | Where defined | Ships |
|---|---|---|---|
| AI-REL-001 | D2 | §3.2 shape; `rules/detection/AI-REL-001.toml` + `detect::rules` | v0.1 |
| AI-REL-002 | D2 | §3.2 shape, credential file instead of config; `rules/detection/AI-REL-002.toml` + `detect::rules` | v0.1 |
| AI-EXF-014 | D3 | §3.3 shape; `rules/detection/AI-EXF-014.toml` + `detect::rules` | v0.1 |
| AI-EXF-020 | D4 | ARCHITECTURE §9.1 signal + the volume modifier in §4 | v0.1 |
| AI-SUP-003 | D3 | ARCHITECTURE §9.1 signal; `rules/detection/AI-SUP-003.toml` + `detect::rules` | v0.1 |
| AI-CRED-002 | D2 | ARCHITECTURE §9.1 signal, event shape of §3.2; `rules/detection/AI-CRED-002.toml` + `detect::rules` | v0.1 |
| AI-MCP-001 | D3 | ARCHITECTURE §9.1 signal; `rules/detection/AI-MCP-001.toml` + `detect::rules` | v0.1 |
| AI-CAN-001 | D1 | §3.5 | v0.1 |
| AI-CAN-002 | D2 | §3.6 | v0.1 (T-034) |
| AI-INV-001, AI-INV-003 | D4→D2 / D2 | threat-model §5 | v0.1 |
| AI-INV-005 | D2 | ARCHITECTURE §9.1 signal (endpoint hijack without a config delta) | v0.2 |
| AI-INJ-005 | D4 | ARCHITECTURE §9.1 signal (untrusted content, then a new domain) | v0.2 |

The seven v0.1 rules without inline YAML are authored from the signals above during
T-033; none may fire before it has a positive *and* a negative fixture
(§8). Rules marked v0.2 keep their coverage row as the contract they must meet.

---

## 4. Scoring

```
score = clamp(base(tier) + Σ modifiers, 0, 100)
base: D1=95, D2=82, D3=70, D4=45
```

| Modifier | Δ | Rationale |
|---|---|---|
| destination never seen on this host | +15 | novel infrastructure |
| destination is a VPS/residential-proxy ASN | +10 | relay pattern |
| egress > 3× the session's p90 for that agent | +10 | volume anomaly |
| agent config changed in the same episode | +20 | control-plane tampering |
| destination in IOC feed | +30 | known bad |
| package installed < 10 min before | +15 | install-time chain |
| destination is the family's declared endpoint | −40 | expected traffic |
| canary marker observed on the wire (DNS/SNI with name visibility, plaintext payload with proxy/high-fidelity) | → 100 | certainty, but only for what was actually seen |

Modifier sum is capped at ±40 to keep one benign signal from dominating. Thresholds:

| Score | Presentation |
|---|---|
| ≥ 80 | **critical** — toast + tray badge, included in the daily digest |
| 60–79 | **high** — one card, batched per episode |
| 40–59 | **info** — timeline only, no interruption |
| < 40 | **log** — evidence retained, never shown |

Confidence is separate from severity and is displayed alongside:
`Certain` (D1), `Likely` (D2/D3), `Possible` (D4).

---

## 5. Baseline and learning mode

The first 7 days run in `learn` mode:

- Profiles per family: typical endpoints, typical egress volume, typical secret reads.
- **Never suppresses D1/D2.** Learning must not create blind spots in the checks that
  matter most.
- Emits a "baseline ready" summary so the user knows when false positives should drop.
- A new install/version resets that family's profile only.

---

## 6. Suppression and dedupe

| Mechanism | Scope | Rules |
|---|---|---|
| dedupe key | `(rule, session, dedupe_fields)` | one finding per key per 10 min |
| incident merge | overlapping episodes of the **same session**, related rules | one card, multiple evidence ids; never across sessions or between two findings with no session |
| snooze | project or rule, **expires** | max 7 days, shown in UI while active |
| allowlist | destination or path, explicit (§6.1) | requires a reason string, audited |
| learn mode | family profile | never applies to D1/D2 |

**Merging and paging.** Two findings merge into one card only when they carry the same non-null session; a finding with no session (a stranger's read, a config write no agent made) is a card of its own and never absorbs or joins another. A rule that joins an open card pages once more, with the card's `incident_id`, when it is D1 or D2 or when it raises the card's severity band; any other joining rule only adds its evidence to the card and sends nothing. "Alerts per real incident" (§9 targets) counts alert envelopes per distinct `incident_id`.

Suppression is always visible: a muted rule appears in `agenthound rules list` with
its expiry and the reason it was muted.

### 6.1 The allowlist

An allowlist entry is a decision the user made on purpose, so it carries the three things
that make a decision reviewable: what was allowed, why, and who allowed it when.

| Field | Meaning |
|---|---|
| `kind` | `destination` or `path` |
| `value` | A destination is the **origin**: scheme, host and port, case-folded, path and trailing slash ignored, so `https://api.anthropic.com/` and `https://api.anthropic.com` are one entry and `https://api.anthropic.com/v1` is too. A path is absolute and exact: no globs, no parent directory, no `~` shorthand. |
| `reason` | Required and non-empty (≤ 200 characters), written by the user. An `allowlist.add` without one is refused, not stored with a placeholder. |
| `who` | `uid:<n>` of the caller the daemon authenticated at the socket. The IPC protocol carries no surface name and the daemon does not invent one, so `who` records the identity it can check rather than the window's name for itself. Never a free-text name and never a value taken from the request body. |
| `when` | The daemon's clock at the add, so two machines' entries order consistently. |

Entries live in the store's `allowlist` table. The table is append-only like `events`: removing
an entry writes a second row (`removed_at`) instead of editing the first, so the history of a
suppression survives the suppression. `allowlist.add` and `allowlist.list` are the only writers
([`desktop.md` §5](desktop.md)); nothing adds an entry from a rule, from learn mode, or from an
install-time default.

Every add is also appended as an event — `allowlist.add`, with the entry's `entry_kind`, `value`,
`reason` and `who` (§1.1) — so the audit log answers "who allowed `api.corp.example`, and why"
even after the entry is removed. The event is written in the same store transaction as the row:
either both exist or neither does.

**What an entry does.** A D3 or D4 finding whose subject is an allowlisted destination or path
carries `subject.allowlisted = true` and is not delivered: it stays in the store as evidence and
appears in the timeline with the entry that allowed it. It never suppresses by rule id — allowing
`api.corp.example` says nothing about the rule that noticed it, and a rule that fires about a
different destination is unaffected.

**What an entry never does.** D1 and D2 are not suppressible (§5): an allowlisted host still
fires when a canary marker reaches it, and an endpoint that leaves its family's declared set is
still a D2 no matter which entries exist. An entry is also not a mute: snooze and learn mode are
time-boxed and scoped differently, and neither one writes to `allowlist`.

Like every suppression, an entry is visible where the rule is: `allowlist.list` returns the entry
with its reason, `who` and `when`, and the incident it silenced keeps the evidence.

---

## 7. Alert contract

Every alert must answer, in five lines or fewer:

1. **What happened** — one sentence, no jargon.
2. **Who** — agent family + version + install path.
3. **Where** — endpoint or path involved.
4. **Why it fired** — the rule, the evidence ids, the confidence.
5. **Do next** — a concrete action (rotate these keys, remove this config, export).

Hard rules: never print a secret value; never claim certainty that the tier does not
support; always link the evidence so the user can audit the decision.

Delivery is a separate concern: the five-line contract is rendered unchanged for the
terminal, the audit log, and each chat adapter, so a finding reads the same in Slack
as in the desktop app and the TUI. Remote sinks default to `minimal` privacy (path *class* instead of a
path, agent family instead of install path). Channels, retries, dedupe and headless
deployment are specified in [`alerting.md`](alerting.md).

---

## 8. Rule lifecycle

1. **Propose** — rule YAML + `why` + references.
2. **Fixtures** — positive event(s) and negative event(s), both machine-readable.
3. **FP estimate** — run against the false-positive corpus; record alerts/day.
4. **Review** — a rule without a negative fixture is rejected by CI.
5. **Sign** — merged rules are bundled and signed with an offline key.
6. **Ship** — clients fetch the bundle; bad signature = keep last known good.
7. **Retire** — rules carry a `supersedes` field so history stays readable.

---

## 9. Evaluation

| Metric | Target (v0.1) |
|---|---|
| Detection, relay scenario | 100 % (config write is deterministic) |
| Detection, secret exfil scenario | ≥ 95 % at ≥ 4 KB egress |
| Detection, postinstall harvester | ≥ 90 % |
| False positives, learn-mode corpus | < 0.2 alerts/day |
| False positives, D1/D2 on benign corpus | 0 |
| Alerts per real incident | ≤ 1.3 (merge effectiveness) |
| Time to alert, kernel event → UI | p99 < 2 s |

Detonation matrix (one container per row): relay setup, npm stealer, MCP exfil,
read-then-POST, whole-repo upload, benign control, legitimate model switch.

If a target regresses, the release is blocked. Detection claims are only published
with the corpus and the harness that produced them.
