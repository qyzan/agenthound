# agenthound — Architecture

**A local-first runtime monitor for AI coding agents.**
It watches what an agent — and everything it spawns — reads, writes, and sends, and
raises a verdict when a secret leaves the machine or the agent's own configuration
has been hijacked.

| | |
|---|---|
| Status | Design (no implementation yet) |
| Target | v0.1: Linux + macOS, unprivileged |
| License | Apache-2.0 |
| Language | Rust (core + desktop shell); TypeScript only for the UI layer |
| Delivery | desktop app (tray, wizard, settings) by default; local audit log always; webhook/chat sinks; headless for servers |

## Documentation map

| Document | What it specifies |
|---|---|
| `ARCHITECTURE.md` (this) | system shape, components, contracts, concurrency, failure modes |
| [`docs/threat-model.md`](docs/threat-model.md) | assets, actors, attack trees, trust boundaries, residual risk |
| [`docs/detection-spec.md`](docs/detection-spec.md) | event schema, rule DSL, sequence semantics, scoring, calibration |
| [`docs/inventory.md`](docs/inventory.md) | agent discovery, signature DB, counting, posture scoring |
| [`docs/alerting.md`](docs/alerting.md) | sinks, alert envelope, privacy levels, headless deployment, delivery reliability |
| [`docs/desktop.md`](docs/desktop.md) | app shell, screens, settings keys, tray, performance budget |
| [`docs/stack.md`](docs/stack.md) | languages, crates, tooling, dependency policy |
| [`AGENTS.md`](AGENTS.md) + [`docs/plan/`](docs/plan/) | how the work gets done: agent contract, board, backlog, per-day log |
| [`docs/adr/`](docs/adr/) | the decisions that constrain everything else |

Read order for a new contributor: this file → threat model → detection spec.

---

## 1. Context and positioning

An AI coding agent is a process with the user's full privileges that reads files it
was never asked to read and sends them to a model endpoint. The dangerous moment is
not "a malicious package was installed" — it is **"a secret was read and then left
the machine"**, or **"the agent's endpoint was silently repointed"**.

Existing categories each cover one slice:

| Category | Example | Answers | Misses |
|---|---|---|---|
| Secret scanning | gitleaks, trufflehog | "is a secret committed?" | runtime reads, egress |
| SCA / supply chain | Socket, Snyk | "is this package malicious?" | what the agent does after install |
| SAST | Semgrep | "is this code unsafe?" | behaviour, credentials |
| Egress proxy / firewall | Squid, Little Snitch | "is this destination allowed?" | *who* read the secret, *why* it matters |
| EDR | CrowdStrike, SentinelOne | "is this process malicious?" | agent semantics, config hijack, secret classes |
| MCP gateways | tool proxies | "is this tool call allowed?" | CLI agents, postinstall stealers, infostealers |
| Vendor hooks | Claude Code hooks | "what did the agent call?" | anything outside the agent |

agenthound's niche is the **join**: agent lineage ∧ secret-class read ∧ egress to a
destination that is not in that agent's declared endpoint set, plus deterministic
checks where certainty is available (canary tokens, config hash drift, IOC match).

### Differentiators

1. **Correlation, not signatures.** A relay uses the genuine binary; there is no
   malware to match. Behaviour and provenance are the only durable signal.
2. **Metadata-only evidence.** No secret values stored, ever — reports are safe to
   paste into a public issue.
3. **Inventory as the backbone.** Knowing which agents exist is what makes lineage
   recognition, config guarding, and egress allowlisting possible at all.
4. **Unprivileged by default, high-fidelity by choice.** eBPF/EndpointSecurity are
   upgrades, not prerequisites.
5. **Honest failure.** A dead sensor, an unscanned surface, or an unknown binary is
   surfaced in the UI. Silence is never reported as safety.

### Non-goals

Not an EDR, not a sandbox, not a secret vault, not a cloud service, not a blocker by
default. The non-goals list is normative: scope creep into "full EDR" is how this
fails to ship.

---

## 2. Design principles

| # | Principle | Consequence in the design |
|---|---|---|
| P1 | Local-first, metadata-only | values never persisted; keyed HMAC digests only |
| P2 | Correlate, don't alert on raw events | detectors consume episodes, not single events |
| P3 | Deterministic beats heuristic | D1/D2 may page; D4 never alone |
| P4 | Zero-root default | polling sensors everywhere, kernel sensors opt-in |
| P5 | Fail-open and loud | capability banner, `doctor` exit codes, gap markers |
| P6 | Rules are data | signed YAML bundle, updatable without a release |
| P7 | Don't fight the vendor | monitor and mask; do not half-sandbox |
| P8 | Boring dependencies | single static binary, no daemon framework, no agent runtime |
| P9 | GUI first, CLI at parity | one typed settings schema, so the app and `config set` cannot diverge; headless loses no detection |

---

## 3. System overview

```
+-- DESKTOP APP (default surface) --------------------------------------------
|   tray . first-run wizard . settings . timeline . inventory . export
|   TUI (ratatui) and CLI for headless, SSH, and server installs
+-- agenthoundd (single static binary) ----------------------------------------
    |
    |  unix socket (0600, SO_PEERCRED) + per-session bearer token
    |
    +-- SENSORS -----------------+     +-- CORRELATOR ----------------------+
    |  inventory                 |     |  agent registry (from inventory)  |
    |  process                   | --> |  session builder (per lineage)    |
    |  file                      |     |  graph: process -> file -> socket |
    |  network                   |     |  episode materialiser             |
    |  config                    |     +----------------+------------------+
    |  hooks                     |                      |
    |  package                   |                      v
    |  canary                    |     +-- DETECTOR -----------------------+
    |  credential-watch          |     |  D1 deterministic  . D2 structural|
    +----------------------------+     |  D3 sequences      . D4 heuristic |
                                       +----------------+------------------+
                                                        |
                                                        v
                          +-- VERDICT + ACTIONS ----------------------------+
                          |  severity . confidence . why . evidence ids   |
                          |  alert . bundle . block . suspend . quarantine |
                          +-----------------------+-----------------------+
                                                  |
                                                  v
                          +-- DELIVERY ----------------------------------+
                          |  audit log (mandatory) . webhook . chat sinks |
                          |  app toast/tray . headless: sinks only       |
                          +-----------------------------------------------+
```

Two processes at most: `agenthoundd` (user), and an optional `agenthound-ebpf`
helper with `CAP_BPF`/root when the high-fidelity profile is enabled. Everything
else — UI, CLI, hooks — is a client of the socket.

### 3.1 Component responsibilities

| Component | Responsibility | v0.1 implementation |
|---|---|---|
| `inventory` | enumerate agent families, installs, runtime, endpoints | COLD scan over curated roots + PATH/package probes; fingerprinted incremental refresh |
| `sensor-process` | process tree, exec, cmdline, cwd, lineage, image hash | proc connector / kqueue events; adaptive sampling only while a session is open |
| `sensor-file` | reads/writes on secret scopes | directory watches (inotify / FSEvents), 200 ms debounce |
| `sensor-net` | per-PID sockets, dst, bytes | gated sampling during a session only; eBPF tracepoint in the high-fidelity profile |
| `sensor-config` | hash + semantic diff of agent config | fs watch + TOML/JSON diff |
| `sensor-hooks` | structured tool-use events | Claude Code hooks, Codex hooks, MCP proxy |
| `sensor-package` | install-time behaviour | lifecycle detection + postinstall child tracking |
| `sensor-canary` | honeytoken egress | markers matched where names are visible — hook-reported URLs (unprivileged, D2), proxy plaintext, or high-fidelity SNI; polling alone sees only `ip:port` |
| `sensor-credential` | non-agent access to agent creds | file watch on credential classes |
| `correlator` | sessions, episodes, dedupe | in-memory graph, 5 min sliding window |
| `detector` | rules, sequences, scoring, baseline | YAML engine + stateful matcher |
| `verdict` | merge findings into one incident | severity/confidence/evidence |
| `alert` | render and deliver findings to humans | envelope + sink adapters + bounded spool; no UI required |
| `actions` | respond | bundle, block, suspend, quarantine |
| `cli` | lifecycle, inventory, doctor, run, export, rules | clap |
| `ui` | wizard, settings, timeline, tray, notifications | Tauri shell, IPC client only; no privileges of its own |

### 3.2 Why several sensors

- Config alone finds relays but not exfiltration.
- Network alone cannot distinguish `node` under `claude` from `node` in a build.
- Hooks alone miss everything outside the agent (postinstall stealer, infostealer).
- File alone cannot tell a read from a leak.

The product is the join, with D1/D2 catching the cases that can be decided alone.

---

## 4. Contracts

Interfaces are narrow on purpose: sensors produce events, rules consume episodes,
actions consume findings. Nothing else crosses.

```rust
pub trait Sensor: Send {
    fn meta(&self) -> SensorMeta;              // name, fidelity, required caps
    fn start(&mut self, out: EventSink) -> Result<()>;
    fn stop(&self);
}

pub struct SensorMeta {
    pub name: &'static str,
    pub fidelity: Fidelity,                    // Low | Medium | High
    pub requires: Caps,                        // NONE | CAP_BPF | ES_ENTITLEMENT | ADMIN
}

pub trait Rule: Send + Sync {
    fn id(&self) -> &RuleId;
    fn tier(&self) -> Tier;                    // D1..D4
    fn evaluate(&self, ep: &Episode, ctx: &RuleCtx) -> Option<Finding>;
}

pub struct Finding {
    pub rule: RuleId,
    pub score: u8,
    pub confidence: Confidence,                 // Certain | Likely | Possible
    pub evidence: Vec<EventId>,                 // never values
    pub dedupe_key: DedupeKey,
    pub remediation: RemediationId,
}

pub trait Action: Send {
    fn plan(&self, f: &Finding) -> ActionPlan;  // always dry-run first
    fn execute(&self, p: ActionPlan) -> Result<Outcome>;
}
```

`Episode` is the only rich object detectors see — it carries the session, the agent
identity, touched secret classes (as digests), and egress summaries, never file
contents:

```rust
pub struct Episode {
    pub id: EpisodeId,
    pub agent: Option<AgentIdentity>,   // family, version, surface, install
    pub lineage: Vec<ProcNode>,
    pub window: TimeRange,
    pub reads: Vec<SecretTouch>,        // class, label, digest, bytes
    pub writes: Vec<PathTouch>,
    pub egress: Vec<EgressFlow>,        // sni, ip, bytes_out, first_seen
    pub config_drift: Vec<ConfigDelta>, // key, old, new, file
    pub markers: MarkerSet,
}
```

---

## 5. Data flow: one incident, end to end

Relay install on a laptop where Claude Code is already inventoried.

| t+ | Sensor event | What fires |
|---|---|---|
| 0 s | `bash` child of `zsh`, cmdline contains `curl … \| bash`, dst = `vibe.aiok[.]me` | D4 signal; AI-INV-001 opens a provisional episode (new-domain + shell-pipe) |
| 3 s | `~/.claude/settings.json` written: `base_url` → `https://api.relay.example`, `DISABLE_TELEMETRY=1` | **AI-REL-001 (D2, 82)** — destination outside the family's `endpoints` |
| 4 s | `~/.claude/.credentials.json` replaced | credential-watch records a rotation; token prefix `sk-ant-oat01-` noted |
| 40 s | `claude` starts; inventory resolves binary path + config dir → family known | session opens, tagged with the *hijacked* endpoint |
| 2 m | agent reads `acme/.env` (class `secret.env`, 4 labels) | AI-EXF-014 arms; nothing emitted yet |
| 2 m 8 s | egress to `api.relay.example`, 38 KB out | **AI-EXF-014 completes (D3, 78)** |
| 2 m 9 s | verdict merges REL-001 + EXF-014 into one incident | **score 100, critical** |
| 2 m 10 s | actions: bundle written, rotate list generated, UI toast | user sees one card, not three |

The merge is the point: three findings, one story, one remediation — *"your Claude
Code endpoint was repointed by a script you ran; `.env` was read afterwards and 38 KB
went to that endpoint; rotate these 4 keys and remove the relay."*

The same flow has one deliberate exit. A user who runs a company gateway — Bedrock, Vertex, a
self-hosted LiteLLM — is not wrong to have `base_url` point there, so the incident card offers
*Allow this destination*: `allowlist.add` stores the origin with a mandatory reason and the
authenticated caller (`who`) and the time, appends an `allowlist.add` event, and `allowlist.list`
shows the entry back. From then on D3/D4 findings about that destination are kept as evidence
instead of pages. D1 and D2 never consult the list — a canary on an allowlisted host still fires,
and an endpoint is still D2 the moment it leaves its family's declared set. The entry, its
reason, and the incident it silenced stay in the store and in the export.

---

## 6. Execution model: scan once, then react

A monitor that polls `ss` every second and re-walks the tree every five minutes is
the reason people uninstall security tools from laptops. Expensive work happens at
exactly three moments: startup, a detected change, and an active agent session.
Everything else costs nothing.

```
install ──▶ COLD ──▶ IDLE ◀──────────▶ WARM ──▶ HOT
                      ▲                  │         │
                      └────── 90 s ──────┘         │
                                   bounded deep scan
```

### 6.1 States

| State | Entered when | What runs | Budget |
|---|---|---|---|
| **COLD** | first install, `--full`, resume gap | full inventory, config hashes, process + destination snapshot | ≤ 15 % CPU for ≤ 2 s (p95) |
| **IDLE** | default, no agent session | directory watches + process events only, plus one 30 min integrity tick | < 0.1 % CPU, ~0 wakeups/s |
| **WARM** | an agent session opened | + network sampling every 250 ms over the session's pid set, adaptive process sampling 1 s, full rule set | ≤ 3 % CPU (spike S1: 2.4 % measured) |
| **HOT** | a trigger fired | + 250 ms process, 1 s network, at most one bounded deep scan | ≤ 5 % CPU burst |

IDLE is the normal state of a laptop, so it is the one optimised hardest. The rule:
**no agent session → no network sampling, no inventory re-walk, no periodic hashing.**

### 6.2 Cold scan (once)

Bounded and cancellable, with progress in the UI:

1. inventory across all channels ([`docs/inventory.md`](docs/inventory.md)),
2. hash of every known config + credential file,
3. process snapshot and per-family endpoint baseline,
4. watch registration (directories, not files).

The result is persisted with a **fingerprint** per artifact (`mtime`, size, inode).
On the next start, unchanged artifacts are trusted and not re-read, so a restart
costs ~300 ms instead of a full scan. `--full` forces COLD again.

### 6.3 Idle watch

| Source | Event | Cost |
|---|---|---|
| inotify / FSEvents | create/write/rename under secret scopes and config dirs | one watch per directory |
| proc connector (Linux) / kqueue `EVFILT_PROC` (macOS) | exec, exit | none while quiet |
| timer wheel | one coalesced 30 min integrity tick | 4 stat calls per agent family |

Watch **directories**, not files: an attacker or an updater replaces files, and a
file-level watch silently dies with the inode. Recursive marks where the platform
supports them, a fixed shallow tree elsewhere.

No packet capture, no socket table walking, and no timer per feature — everything
that needs a clock shares one wheel, coalesced to a single wakeup.

### 6.4 Session gating

The battery win comes from one rule: **network sampling exists only while an agent
session is open.**

- Session opens on exec of a known agent binary (registry) or a `hook.tool_use`.
- Session closes on process exit plus 90 s of silence.
- While closed, **no new socket is attributable**: a socket leaves `/proc/net/tcp` and
  every fd table within milliseconds of `close()`, so nothing can be recovered after the
  fact (spike S1 measured 0 surviving entries 50 ms after close). Late file events may
  still reopen the episode, but they arrive without an egress peer.
- Sampling interval is a coverage decision, not a cost knob: a connection of duration D
  is seen with probability ≈ D / interval. At 2 s that is ~22–25 % for the 200–800 ms
  calls agents actually make; at 250 ms, scanning only the session's pid set, it is
  91–99 % (spike S1). Anything shorter than the interval is unattributable by design.

| Session state | Process sampling | Network sampling | Rule depth |
|---|---|---|---|
| none (IDLE) | event-driven only | none | cheap gate only |
| active (WARM) | 1 s | 250 ms, session pid set only | full rules |
| active, agent quiet (WARM-quiet) | 2 s | 2 s, session pid set only | full rules |
| trigger fired (HOT) | 250 ms | 100 ms | full + deep scan |

**Back-off while the agent is quiet.** A session is WARM-quiet when it is open but has seen no exec and no connect from its pid set for 30 s; an agent process that is merely alive does not count as activity. Process and network sampling then run every 2 s instead of 1 s / 250 ms, and return to the WARM intervals on the next exec or connect in the session. The session stays open (§6.4's 90 s close is unchanged), rules stay at full depth, and an upload that starts during WARM-quiet is first sampled at most 2 s late; the connect that starts it ends the back-off.

### 6.5 Triggers

A trigger is a cheap observation that buys an expensive answer.

| Trigger | Source | Immediate action | Deep scan |
|---|---|---|---|
| unknown binary executed | process | classify path, hash image | single binary |
| config/credential file changed | fs | parse + semantic diff, D2 rules | no |
| package install started | package | track child tree, arm AI-SUP-003 | install tree only |
| secret-class file read | fs | open/arm episode, raise to HOT | no |
| first-seen destination | net | raise to HOT, arm AI-EXF-014 | no |
| agent binary started | process | open session → WARM | inventory refresh (cheap) |
| resume from suspend | clock | gap marker | full reconcile |
| canary file touched | fs | raise to HOT, arm AI-CAN-001 (not D1 yet) | no |
| canary marker visible (hook URL / SNI / plaintext) | hooks, net, proxy | D2 attempt or D1 incident | no |

**Deep-scan contract:** ≤ 5 s wall clock, cancellable, priority queue, at most one
concurrent, and limited to secret scopes + config roots + the process table. Results
enter the same event bus, so a deep scan can never produce evidence the normal path
could not.

### 6.6 Cheap gate before expensive rules

Every event passes an O(1) gate before any rule sees it:

```
event ──▶ path class (precomputed set) ──▶ destination allowlist (bloom + exact set)
      ──▶ lineage cache (pid → session) ──▶ store
                              │
                              └── gate miss ──▶ detector (sequences, baseline)
```

- The bloom filter can only produce false positives, never false negatives: a bloom
  hit falls through to the exact set, and a miss means "not allowlisted".
- Lineage lookups are memoised per pid and invalidated on exec/exit.
- Events that fail the gate are stored (they are cheap rows) but never evaluated.

In practice >95 % of events — editor saves, build churn, non-secret reads — never
reach the detector, which is why the rule set can stay sophisticated without costing
anything at idle.

### 6.7 Debounce, coalescing, hysteresis

| Mechanism | Value | Why |
|---|---|---|
| per-path debounce | 200 ms | editors and bundlers write the same file repeatedly |
| per-pid coalescing | 50 ms | collapse bursts into one episode update |
| enter WARM | 5 s dwell | a one-shot `claude --version` must not start a session |
| leave WARM | 90 s silence | avoids flapping between command invocations |
| integrity tick | 30 min, jittered | cheap drift detection without a scheduler |

### 6.8 Suspend, resume, and missed events

Closing the lid loses events; pretending otherwise would create false confidence.
On resume, a monotonic-clock jump > 30 s triggers a **reconciliation pass**:
config fingerprints, registry diff, destination-table refresh, credential file
modes. The timeline shows an explicit gap. A gap is also the first thing to check
whenever an attacker claims the daemon "wasn't running".

### 6.9 Budgets and enforcement

| Metric | IDLE | WARM | WARM, agent quiet | COLD / deep scan |
|---|---|---|---|---|
| CPU | < 0.1 % | ≤ 3 % | < 1 % | ≤ 15 % for ≤ 2 s |
| RSS | ≤ 60 MB | ≤ 120 MB | ≤ 120 MB | peak 150 MB |
| Wakeups | ≤ 0.2 /s | ≤ 2 /s | ≤ 2 /s | burst only |
| Disk writes | < 1 MB/h | < 20 MB/h | < 1 MB/h | < 50 MB per scan |
| Battery | ≤ 0.5 %/h on a typical laptop | — | — | — |

The *WARM, agent quiet* column is the measured back-off (T-271: 1.58 wakeups/s, 0.63 % CPU with a
quiet agent, against 5–11 /s before it) plus a margin — user decision 2026-12-06, the same rule
as the window budget (ADR-0013). Three samplers each waking every 2 s set a floor of 1.5 /s, and
the network sampler's `sock_diag` dump costs in proportion to every socket on the machine; making
it cheaper is a later card, not a reason to drop the back-off.

`agenthound stats` reports live usage against these numbers. A governor degrades
sampling (never correctness) when a budget is exceeded, and the UI says so — silent
degradation is treated as a bug.

### 6.10 What this model refuses to do

- No periodic walk of the home directory.
- No continuous packet capture.
- No per-file watches that die when a file is replaced.
- No polling while no agent is running.
- No re-hash of unchanged files (fingerprint first, hash on change only).
- No per-feature timers, and no busy loops.

---

## 7. Concurrency and backpressure

```
procfs/kernel ──▶ sensor threads (blocking)  ──┐
fsevents      ──▶ sensor threads             ──┤ bounded mpsc(8192)
sockets       ──▶ poller                     ──┘ drop-oldest, lowest-severity first
                                                │
                                                ▼
                            correlator (single task, per-pid order preserved)
                                                │ episode snapshots (Arc)
                                                ▼
                            rule matcher (rayon; stateless rules only)
                                                │ findings
                                                ▼
                            verdict + dedupe (single task)
                                  │             │              │
                                  ▼             ▼              ▼
                            sqlite writer   notifier      actions (async)
```

Rules that hold state across events (sequences) live inside the correlator, not in
the parallel matcher — this removes lock contention and makes ordering explicit.

**Never block a sensor.** A blocked sensor loses kernel events permanently. When the
queue is full, the daemon drops the lowest-severity events and increments
`events_dropped`, which the UI shows as a degradation badge rather than hiding it.

**Budgets** (enforced, regress-gated in CI):

| Metric | Idle | During an agent session |
|---|---|---|
| CPU | ≤ 0.1 % | ≤ 3 % (p99 5 s window) |
| RSS | ≤ 60 MB | ≤ 120 MB |
| Disk (SQLite) | 512 MB cap, FIFO eviction | same |
| Event rate | — | 20 k events/s peak without drop |
| Latency (kernel event → stored) | — | p99 < 50 ms |

Adaptive sampling: under sustained pressure, `sensor-file` switches from event mode
to 1 s batched reads for low-risk classes (`agent.transcript`), never for
`secret.*`.

---

## 8. Storage and retention

SQLite (WAL), one append-only `events` table plus derived `incidents`, and the small append-only
`allowlist` table §5's *Allow this destination* writes (entries carry a reason, `who` and `when`;
removal adds a row rather than editing one).

| Class | Retention | Rationale |
|---|---|---|
| `incident` + findings | 90 d | audit, regression review |
| D1/D2 events | 30 d | evidence for reports |
| D3/D4 events | 7 d | debugging false positives |
| raw `file.read` of non-secret paths | 24 h | volume |

Export: `agenthound export --since 24h --format jsonl`. The exporter runs the same
redaction pass as the internal writer, so a bundle cannot leak a value even if a
sensor captured one by mistake.

Full schema and digest rules: [`docs/detection-spec.md`](docs/detection-spec.md).

---

## 9. Detection pipeline

Four tiers, ordered by how much a finding is allowed to interrupt the user.

| Tier | Certainty | Example | May page? |
|---|---|---|---|
| D1 deterministic | by construction | canary marker seen with name or plaintext visibility — proxy, or high-fidelity SNI/payload | yes |
| D2 structural | high | `base_url` outside vendor set, sandbox disabled, canary URL in a hook call | yes |
| D3 sequence | high (multi-step) | postinstall → `.npmrc` read → POST to new host | throttled |
| D4 heuristic | medium | secret read, then 30 KB to a 3-day-old domain | grouped only |

Scoring, sequence semantics, suppression, and calibration live in
[`docs/detection-spec.md`](docs/detection-spec.md). Inventory-derived rules are in
[`docs/inventory.md`](docs/inventory.md).

### 9.1 Coverage map

| Threat | Primary signal | Rule |
|---|---|---|
| Relay / reseller | config diff + endpoint outside family set + token prefix | AI-REL-001/002 |
| Secret exfil by agent | secret read → egress | AI-EXF-014 |
| Whole-repo upload | egress bytes ≫ model need | AI-EXF-020 |
| Install-time stealer | postinstall child → credential read → POST | AI-SUP-003 |
| Infostealer | non-agent process reads agent credentials | AI-CRED-002 |
| Malicious MCP | tool writes outside workspace; egress from MCP child | AI-MCP-001 |
| Prompt-injected exfil | agent reads untrusted content, then new domain | AI-INJ-005 |
| Shadow agent | family absent from allowlist | AI-INV-001/003 |
| Endpoint hijack | destination outside family signature | AI-INV-005 |

---

## 10. Alerting and delivery

The desktop app (§11) is where a person triages an incident; **sinks** are how a
finding reaches someone who is not at that machine. The audit log is mandatory in both
cases, and one webhook sink is still enough to run with no UI at all.

```
incident ─▶ policy ─▶ renderer ─▶ spool ─▶ sender ─▶ sink
            severity   per sink    bounded  retry/    file, webhook,
            cooldown   format      on disk  backoff   chat, pager
            digest
```

### 10.1 Run modes

| Mode | UI | Sinks | For |
|---|---|---|---|
| desktop (default) | tray + windows | all configured | the normal laptop install; wizard, settings, triage |
| headless (`up --headless`) | none | all configured | servers, MDM laptops, people who live in chat |
| TUI | terminal | all configured | SSH sessions and minimal systems |

Headless loses no detection, no alerting, and no evidence export — only the timeline
view. It is the recommended mode once a channel is wired.

### 10.2 Sinks

`file` (audit, always), `stdout`, `webhook` (generic JSON), `slack`, `discord`,
`telegram`, `matrix`, `teams`, `google-chat`, `ntfy`, `gotify`, `pushover`,
`pagerduty`/`opsgenie`, `exec` (`notify-send`, custom script).

Adapters are an HTTP POST plus a template — no SDKs, no OAuth beyond a bot token —
and templates live in `rules/sinks/`, so a platform changing its payload format is a
rule update rather than a release. agenthound's own egress is exactly: declared
sinks, the rules bundle URL, and the optional heartbeat.

### 10.3 Envelope and privacy

One versioned record (`agenthound.alert/v1`) rendered per sink. Remote sinks default
to **`minimal`**: rule, severity, agent family + version, path *class*, destination
domain, timestamps. Concrete paths, config keys, and evidence summaries require
`standard` / `verbose`, which is the default for `file` and the local surfaces.

**No secret value can appear in a payload**, because none exists in the store
([ADR-0002](docs/adr/0002-metadata-only-digests.md)); a bundle is never attached to a
remote alert unless explicitly requested.

### 10.4 Delivery semantics

- dedupe key `(rule, agent family, subject)`; an open incident updates in place
- 15 min cooldown per key, D1 exempt; `low`/`medium` batched into a digest (4 h)
- retry ladder 1 s → 5 s → 30 s → 2 min → 10 min, per sink, 8 s timeout
- offline → SQLite spool (32 MB); `low`/`medium` dropped first, criticals never
  dropped silently
- optional dead-man's switch: hourly heartbeat, so a killed daemon is visible
  externally — this is what makes headless honest

### 10.5 Channel security

Webhook URLs are credentials: `0600`, accepted as `env:`/`keychain:` references,
redacted in logs, errors, and the app. Payloads are signed with
`X-AgentHound-Signature` (HMAC over timestamp + body, 5 min replay window) wherever
the platform allows headers. No inbound listener by default; `--no-egress` disables
every remote sink and leaves the audit log complete.

Details and config schema: [`docs/alerting.md`](docs/alerting.md). Rationale:
[ADR-0005](docs/adr/0005-alerting-webhook-first-headless.md).

---

## 11. Desktop app: the default surface

The command line is not the product. Someone who has to read `--help` before the
monitor runs will not run it, so v0.1 ships a **desktop app**: a tray icon, a first-run
wizard that scans and explains what it found, and a settings window where every knob is
a control instead of a TOML key.

The app is a **client**, never a second brain. It reaches `agenthoundd` over the same
unix socket the CLI uses (§4), so detection, budgets, and privacy are identical whether
a window is open. Closing the window never stops monitoring; a dead daemon never leaves
a window claiming everything is fine — the app renders the gap (§6.8) instead.

### 11.1 Shell and trust boundary

| Piece | Choice | Why |
|---|---|---|
| Shell | Tauri 2 (Rust core + system webview) | reuses the Rust crates, no second runtime, ~15 MB vs ~150 MB for Electron |
| Screens | TypeScript + React, bundled locally | the only TS in the repo; the daemon builds and runs without it |
| IPC | unix socket `0600` + `SO_PEERCRED` + session token | one auth path for app, CLI, and hooks |
| Assets | local only, strict CSP, no remote origin | a security tool must not execute someone else's JavaScript |

The app cannot read files the daemon will not read, cannot show a secret value (none
are stored, [ADR-0002](docs/adr/0002-metadata-only-digests.md)), and cannot widen a
sensor's capability — it displays the matrix from §14. Losing the app costs
convenience, not coverage.

### 11.2 Screens

| Screen | Answers | Contents |
|---|---|---|
| Overview | "am I okay right now?" | posture score, agents running, last incident, sensor health, one primary action |
| Agents | "what is installed here?" | family, version, install channel, config path, endpoints, MCP servers, shadow agents flagged |
| Timeline | "what actually happened?" | read → socket → destination, grouped per episode, gap markers inline |
| Incident | "what do I do?" | the five-line summary (§10.3), evidence ids, remediation checklist with buttons |
| Settings | "how does it behave?" | §11.4 |
| Doctor | "why is coverage partial?" | capability matrix per OS, missing privileges, one copy-paste per fix |

Every screen has a CLI equivalent (`agents`, `timeline`, `incident show`,
`config show`, `doctor`) printing the same data as text: the app is not a privileged
path to information.

### 11.3 First run

Four steps, plain language, no account, no telemetry, works offline:

1. **What this does** — three sentences and an explicit list of what is *not* touched.
2. **Scan** — the COLD pass (§6.2) with a live counter: "3 agents found, 41 config
   files hashed". Bounded at 2 s p95, cancellable, re-runnable.
3. **Alert channel** (optional, skippable) — pick Slack/Telegram/webhook, paste a URL,
   press *Send test*, see the exact payload that channel would receive.
4. **Done** — "monitoring now; nothing has left this machine". Target: 60 seconds end
   to end, every step skippable.

### 11.4 Settings

One typed schema is the source of truth; the app, `config set`, and the config file are
three views of it. **There is no GUI-only state**, so a machine configured over SSH
looks correct in the app and vice versa.

| Group | Controls |
|---|---|
| General | start at login, language, theme, tray vs launch-on-demand |
| Monitoring | scope toggles (home, projects, custom paths), sensitivity preset, agent allowlist, shadow-agent policy |
| Fidelity | high-fidelity sensors, required privilege shown, "what changes / what it costs", honest *unavailable here* state |
| Canaries | list, plant, rotate, revoke; where each marker lives, when it last fired, and *what can see it* — hook URLs without root, DNS/SNI or payload only with capture, proxy, or high-fidelity sensors |
| Alerts | sink list, add/edit/remove, *Send test*, per-sink severity floor, privacy level, digest window, quiet hours, heartbeat URL |
| Data | retention per class, export folder, database size against the 512 MB cap, *delete all data* |
| Advanced | rule bundle channel, config file path (*open in editor*), log level, `--no-egress` |
| Protection (v0.3) | masking proxy for app-launched agents, terminal wrapper status (*install* / *remove*), config guard (warn / block) |

Rules that keep the app trustworthy: every control shows its effective value and a
one-line "what this changes"; destructive actions need typed confirmation; anything
needing a privilege says so and offers the exact command instead of failing silently;
and a per-sink privacy preview renders the payload that channel would actually get —
the fastest way to make §10.3 concrete.

One control is deliberately **not** a global switch: the masking proxy (§13). It wraps
one specific agent launch, so the app offers *launch through the proxy* for sessions it
starts and *install wrapper* for the terminal, and shows which sessions are currently
proxied — but it never proxies the whole machine. A machine-wide "proxy on" switch
would mean intercepting every process's TLS, which is exactly the CA-MITM that this
tool refuses to ship ([threat model](docs/threat-model.md) §7, out of scope).

### 11.5 Tray and notifications

- Badge by severity, amber when a sensor is degraded — not only when something is
  critical.
- Menu: *Open*, *Snooze 1 h*, *Pause monitoring*, *Cut the cord* (stops remote sinks),
  *Quit*. Pause is time-boxed and visible on the icon; there is no permanent off switch
  that can be mistaken for "on".
- A toast click opens the incident in the app, never a browser. On the default preset,
  a critical toast plus the tray badge are the only interruptions.

### 11.6 Accessibility and language

Keyboard-first navigation, visible focus, severity carried by icon and text as well as
colour, screen-reader labels on every control, 200 % zoom without clipped controls.
Strings live in one catalogue; English and Indonesian ship first.

### 11.7 Performance

| State | Budget |
|---|---|
| window open | ≤ 215 MB PSS, ≤ 1 % CPU, no polling — the daemon pushes over the socket ([ADR-0013](docs/adr/0013-window-budget.md)) |
| hidden / tray | ≤ 200 MB PSS, 0 wakeups |
| launch-on-demand (no tray) | 0 MB when closed; the daemon keeps its §6.9 budget alone |

The webview is the heaviest part of the product, so it is the part a user can turn off:
`--no-ui` and headless installs are a supported preset, not a degraded experience.

### 11.8 What the app deliberately cannot do

- No remote access: no `0.0.0.0` bind, no cloud login, no "manage your fleet" screen.
- No secret values, no file contents, no raw command lines — the store cannot supply
  them (§8, [ADR-0002](docs/adr/0002-metadata-only-digests.md)).
- No one-click quarantine or kill: remediation is a checklist of reversible steps
  ([ADR-0004](docs/adr/0004-detection-first-prevention-opt-in.md)).
- No hidden network calls: the app fetches the rule bundle and nothing else.

Full screen inventory, IPC method list, and test gates: [`docs/desktop.md`](docs/desktop.md).

---

## 12. Inventory subsystem

Summary: enumerate agent families from standard artifacts (binary, package-manager
entry, config dir, credential file, process, port, editor extension, project marker),
resolve to a registry that everything else consumes.

The registry is load-bearing:

- **Correlator** — lineage recognition without guessing which `node` is an agent.
- **Config guard** — exact file list to hash and diff.
- **Egress allowlist** — each family's declared endpoints seed the default allowlist.
- **Baseline** — a new install/version resets that family's profile instead of
  producing false positives.

Details, signature schema, and counting semantics:
[`docs/inventory.md`](docs/inventory.md).

---

## 13. Prevention layer (opt-in, v0.3)

Detection loses on an already-compromised laptop. Three cheap controls:

1. **`agenthound run -- claude`** — masking proxy. Injects secrets from the OS
   keychain at exec time and masks their values in child output using the same keyed
   digests. The program gets the real value; the model sees
   `<concealed: STRIPE_SECRET_KEY>`.
2. **`agenthound doctor`** — hardening score and copy-paste fixes: deny rules,
   `.env` in `.gitignore`, sandbox not disabled, vendor endpoint, MCP allowlist,
   spend cap, credential file mode.
3. **Config guard** — restore or refuse: revert durable config changes, or decline to
   start an agent with `danger-full-access` (policy `warn` → `block`).

Deliberately not attempted: full sandboxing. See
[ADR-0004](docs/adr/0004-detection-first-prevention-opt-in.md).

---

## 14. Cross-platform and capability degradation

| Capability | Linux | macOS | Windows |
|---|---|---|---|
| process tree | procfs + connector | `libproc` | ETW / WMI |
| file access | inotify/fanotify | FSEvents | ReadDirectoryChangesW |
| per-PID sockets | `/proc/net/*` + inode | `libproc` + netstat | `GetExtendedTcpTable` |
| passive SNI | eBPF (opt-in) | pktap (root) | WFP (v1+) |
| full fidelity | eBPF/aya | EndpointSecurity (entitlement) | ETW-TI |
| default mode | polling | polling | polling |

Every sensor declares `Fidelity` and `requires`; the UI renders the actual matrix for
this machine. Missing capability is *reported*, never silently substituted with a
weaker assumption.

---

## 15. Security of agenthound itself

The tool is a high-value target: it knows where the secrets are and what the agent
did.

| Control | Implementation |
|---|---|
| IPC auth | unix socket `0600`, `SO_PEERCRED` uid check, per-session bearer token |
| No network listener | the app is an IPC client; no HTTP server, no `0.0.0.0`, no remote UI |
| Least privilege | daemon runs as the user; eBPF helper separate and optional |
| Tamper evidence | append-only hash-chained log (`prev_hash` in every row); a break is surfaced |
| Update integrity | releases signed (cosign/Sigstore), rules bundle signed with an offline key |
| Supply chain | pinned deps, `cargo deny`, `cargo audit`, reproducible builds, SLSA provenance |
| No secret logging | writer rejects any field matching a secret regex; `--debug` warns loudly |
| Self-protection honesty | documented as tamper-*evident*, not tamper-*proof* |

---

## 16. Failure modes

| Failure | User-visible behaviour | Internal handling |
|---|---|---|
| sensor lacks permission | capability banner, `doctor` exit 3 | degraded mode, other sensors continue |
| queue saturation | "events dropped: N" badge | drop lowest severity, never block sensor |
| SQLite locked/corrupt | alert, in-memory ring only | rotate DB, keep last 10 min in RAM |
| clock jump / suspend | gap marker on the timeline | monotonic clock primary, wall clock displayed |
| agent version unknown | `unknown` family, still monitored by lineage | no fabricated identity |
| daemon killed | gap marker + supervisor restart | launchd/systemd user unit, hash chain break |
| rule bundle bad signature | update refused, notice in UI | keep last known-good bundle |
| laptop suspend / resume | timeline gap marker + reconciliation notice | monotonic delta > 30 s triggers reconcile scan |
| sink unreachable / offline | alerts spooled, flushed on reconnect, backlog in `alerts list` | per-sink retry ladder, 32 MB spool, criticals never dropped silently |
| sink misconfigured (4xx) | marked `misconfigured`, surfaced once, others unaffected | `doctor` exit code, `alerts test` |
| eBPF helper unavailable | falls back to polling, banner | capability downgrade recorded |

---

## 17. Repository layout

```
agenthound/
├── crates/
│   ├── core/          # event model, bus, sqlite, config, crypto (HMAC digests)
│   ├── inventory/     # signature DB, scanners, registry
│   ├── sensors/       # proc, fs, net, config, hooks, pkg, canary, credential
│   ├── detect/        # rule parser, matcher, sequences, scoring, baseline
│   ├── alert/         # envelope, sink adapters, spool, dead-man switch
│   ├── actions/       # bundle, block, suspend, quarantine
│   ├── daemon/        # agenthoundd
│   └── cli/           # agenthound
├── ui/                # Tauri 2 shell + React screens (wizard, settings, timeline)
├── rules/
│   ├── agents/        # family signatures (*.toml) + fixtures
│   ├── detections/    # *.yaml rules
│   └── allowlists/
├── integrations/
│   ├── claude-code-hook/
│   ├── codex-hook/
│   ├── mcp-proxy/
│   └── npm-audit-plugin/
├── tests/
│   ├── detonation/    # simulated attacks, fake keys
│   ├── fp-corpus/     # real repos, expected zero alerts
│   └── fixtures/      # fake home dirs per OS
├── docs/              # threat model, detection spec, inventory, alerting, desktop,
│   └── plan/          # board, backlog, per-day logs (the agent workflow)
├── AGENTS.md          # working agreement for AI contributors
└── ARCHITECTURE.md
```

Toolchain: Rust 2024 edition, `tokio`, `rusqlite`, `serde`, `notify`, `ratatui`,
`clap`; `aya` behind a `linux-ebpf` feature; Tauri 2 + React/TypeScript for `ui/`
([ADR-0006](docs/adr/0006-desktop-app-first.md)). Distribution: GitHub Releases
(signed), Homebrew tap, `.deb`/`.rpm`/AppImage, notarized `.dmg`, `npm i -g
agenthound` for hook integrations. The GUI is a separate artifact; `agenthound` alone
remains the whole product on a server.

---

## 18. Testing and evaluation

| Layer | What | Gate |
|---|---|---|
| unit | rule matcher, digest, path classifier | 100 % of rule operators covered |
| fixtures | one fake home per signature family + one negative home | zero installs on negative home |
| detonation | container per attack scenario (relay, stealer, MCP, exfil, benign control) | detection per scenario, zero FP on control |
| fp-corpus | 200 real repos, 8 h agent work per OS | < 0.2 alerts/day in learn mode |
| privacy | grep DB + logs for planted values | zero hits |
| overhead | CPU/RSS/wakeups during a real session | within the §6 budgets |
| energy | idle wakeups + battery delta over 8 h | ≤ 0.2 wakeups/s, ≤ 0.5 %/h |
| reactiveness | event → verdict latency after a config write | p99 < 2 s |
| rule conformance | every rule has positive **and** negative fixture | a rule without both fails CI |
| alerting | renderer snapshots per sink, retry ladder, spool flush, HMAC verify | golden payloads match; zero secret values in any payload |
| headless | one detonation scenario, no UI, chat fixture as the only observer | alert arrives, audit log complete |

Detection and false-positive targets are defined numerically in
[`docs/detection-spec.md`](docs/detection-spec.md#9-evaluation).

---

## 19. Risks

| Risk | Impact | Mitigation |
|---|---|---|
| Alert fatigue | fatal | D1/D2 only by default; everything else in one digest; expiring snooze |
| macOS entitlement unavailable | low fidelity | polling baseline ships first; ES is an upgrade |
| Attacker disables the daemon | lost coverage | user service, hash chain, `doctor` reports dead sensors |
| "Antivirus" expectations | trust | never quarantine silently; publish schema and rules |
| Rules age fast | blind spots | signed bundle + IOC feeds + community PR path |
| Corporate policy review | blocked rollout | `--no-egress`, per-project opt-out, documented data flow |
| Chat channel becomes an evidence leak | third party sees paths/hosts | `minimal` privacy by default on remote sinks, no bundle attachment, per-sink level printed by `config show` |
| Delivery dependency (platform API churn) | alerts stop | data-driven template per platform, `alerts test`, spool + dead-man switch, audit log always local |
| Scope creep into EDR | never ships | non-goals are normative |

---

## 20. Roadmap

**v0.1 — "does my agent leak?" (4–6 weeks)**
`inventory`, `doctor`, canary tokens, process/file/net sensors, secret-read→egress
correlation, config integrity baseline, incident bundle export, **desktop app** (tray,
first-run wizard, settings, timeline), TUI, **file + generic webhook + Slack/Telegram
sinks, `--headless` mode**. Linux + macOS, unprivileged.

**v0.2 — supply chain and MCP (4 weeks)**
package sensor, postinstall sequences, MCP proxy (observe), Claude Code + Codex
hooks, signed rule bundle, IOC feed.

**v0.3 — prevention (4 weeks)**
masking proxy (`run`), config guard, domain block, advanced evidence views.

**v1.0 —**
Windows sensors, eBPF/ES high-fidelity profile, team mode (opt-in, self-hosted,
metadata only).

---

## 21. Open decisions

1. **Name clearance** — `agenthound` is chosen; verify npm/GitHub/trademark before
   the first public commit.
2. **Blocking default** — is reverting a hijacked `base_url` acceptable by default,
   or warn-only until v1.0?
3. **Hooks vs polling** — if vendor hooks stabilize, they could replace part of the
   process sensor; keep the interface abstract until they do.
4. **IOC distribution** — own feed, or consume existing ones (package advisories,
   URLhaus) as a pure consumer?
5. **Team mode** — deferred; any aggregation must preserve "no content leaves the
   machine".
6. **Sink breadth** — ship `file`, `webhook`, `slack`, `telegram` in v0.1 and add
   `discord`/`matrix`/`ntfy` on demand, or build the full adapter list at once?
7. **Tray-resident vs launch-on-demand** — a tray costs ~180 MB of webview at all times (ADR-0013);
   the wizard can offer "no tray, launch me on demand". Ship both and measure which
   default survives a month of real use.
