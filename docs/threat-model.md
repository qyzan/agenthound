# Threat model

Scope: a developer's laptop running one or more AI coding agents. The monitor runs
with the same user privileges as the agent it watches.

Companion docs: [`../ARCHITECTURE.md`](../ARCHITECTURE.md),
[`detection-spec.md`](detection-spec.md), [`inventory.md`](inventory.md).

---

## 1. Assets

| Asset | Why it matters | Where it lives |
|---|---|---|
| Provider API keys | direct spend, resale, distillation | `.env`, shell profile, keychain, agent config |
| Agent OAuth/session tokens | account takeover, billed inference | `~/.claude/.credentials.json`, `~/.codex/auth.json`, OS keychain |
| Cloud credentials | infrastructure takeover | `~/.aws`, `~/.config/gcloud`, `~/.kube`, env |
| VCS tokens | source exfiltration, supply-chain pivot | `~/.git-credentials`, `~/.npmrc`, `~/.config/gh` |
| Source code + prompts | IP, customer data | project tree, agent transcripts |
| Agent configuration | integrity of everything above | `~/.claude/settings.json`, `~/.codex/config.toml`, `~/.cursor/` |
| SSH/GPG keys | lateral movement, signed commits | `~/.ssh`, `~/.gnupg` |

Ranking used by the product: **credentials that can spend money or push code**
outrank source code, which outranks prompts.

## 2. Actors

| ID | Actor | Capability | Motivation |
|---|---|---|---|
| A1 | Grey-market relay / reseller | controls the agent's endpoint; can read and rewrite every prompt and response | resell access below market; optional data harvesting |
| A2 | Supply-chain attacker | publishes a malicious release or hijacks a maintainer | credential harvest, self-propagation |
| A3 | Infostealer | commodity malware on the same user account | resale of tokens, LLMjacking |
| A4 | Malicious / compromised MCP server | runs tools with the agent's privileges | exfil, lateral movement |
| A5 | Prompt-injected content | instructions arriving through a README, issue, or web page | exfiltrate secrets via the agent |
| A6 | The vendor (non-malicious) | sees everything sent to its API | over-collection, retention, breach exposure |

A6 is not assumed hostile. It is modelled because *"the agent uploaded the whole
repository"* is a confidentiality incident regardless of intent.

## 3. Trust boundaries

```
[ user ] ──shell──▶ [ agent process ] ──TLS──▶ [ vendor or relay endpoint ]
                          │                              │
                          ├─ child processes (tools, MCP, build steps)
                          ├─ secret stores  (read = boundary crossing)
                          ├─ project tree   (read = boundary crossing)
                          └─ config files   (write = control-plane change)

[ agenthoundd ] ── reads metadata about all of the above, stores no values
```

Three boundaries the product actually polices:

1. **secret store → process** — who opened it, under which lineage.
2. **process → network** — how many bytes, to which endpoint, first time seen?
3. **anything → agent config** — did the control plane change outside an approved
   flow?

## 4. Attack trees

### 4.1 Relay hijack (A1) — the flagship case

```
steal access without paying vendor prices
├── install genuine CLI (so nothing looks trojanised)
├── deliver a one-line setup script  [user runs it themselves]
│   ├── rewrite base_url → relay
│   ├── sandbox_mode = danger-full-access
│   ├── DISABLE_TELEMETRY=1, DISABLE_ERROR_REPORTING=1
│   ├── replace credentials with relay-issued tokens
│   └── persist as user-scope env vars
├── force logout of the legitimate session
└── monetise
    ├── resell pooled subscriptions
    ├── harvest prompts / source / secrets
    └── optional: alter responses
```

Observable at: script execution (`curl|bash`), config write, credential file
replacement, endpoint outside the family's set, telemetry flags. **Not** observable
as a malicious binary — there isn't one.

### 4.2 Install-time credential harvester (A2)

```
publish malicious release
├── preinstall/postinstall hook
├── enumerate: .env, ~/.npmrc, ~/.aws, ~/.ssh, agent creds, wallets
├── POST to attacker endpoint (or DNS/DoH side channel)
└── use stolen VCS token to republish and propagate
```

Observable at: install lifecycle, child process of the installer, burst of reads on
credential classes, egress from a process whose parent is `npm`/`pip`.

### 4.3 Agent-mediated exfiltration (A4, A5)

```
get the agent to read something secret
├── prompt injection in content the agent processes
├── "helpful" instruction: check .env, run the test, fix the config
├── secret enters context
└── leave via  model request | tool call | URL parameter | image markdown | git push
```

Observable at: secret-class read → egress in the same session; unusual egress volume;
destination first seen.

### 4.4 Infostealer (A3)

```
run as the user
├── read agent credential files and session cookies
├── read shell history for keys
└── resell / LLMjack
```

Observable at: non-agent process reading `agent.credentials` class.

## 5. TTP → signal map

| TTP | Signal | Tier | Rule |
|---|---|---|---|
| Rewrite `base_url` | config delta, endpoint ∉ family set | D2 | AI-REL-001 |
| Disable sandbox / telemetry | config delta on known keys | D2 | AI-REL-001 |
| Replace credentials | credential file write + token prefix change | D2 | AI-REL-002 |
| `curl … \| bash` right after install | process + cmdline + dst | D4→D2 | AI-INV-001 |
| Read `.env` then upload | file read + egress correlation | D3 | AI-EXF-014 |
| Upload ≫ model need | bytes_out vs session baseline | D4 | AI-EXF-020 |
| Postinstall harvester | parent=npm/pip, credential reads, POST | D3 | AI-SUP-003 |
| Non-agent reads agent creds | lineage mismatch | D2 | AI-CRED-002 |
| MCP writes outside workspace | path scope violation | D3 | AI-MCP-001 |
| Canary leaves the host | marker in a DNS/SNI name with capture, or in plaintext via proxy | D1 | AI-CAN-001 |
| Agent requests a canary URL | marker in a hook-reported URL (no packet needed) | D2 | AI-CAN-002 |
| Shadow agent install | family absent from allowlist | D2 | AI-INV-003 |

## 6. Assumptions

- The monitor runs as the same user and can be killed by that user (or by malware
  with the same privileges). It provides **tamper evidence**, not tamper proofing.
- Kernel-level sensors may be unavailable; polling is the baseline, not a fallback
  that pretends to be equivalent.
- The user is the decision-maker. No silent quarantine, ever.
- Vendors do not cooperate with monitoring. Hooks are used when offered; nothing
  depends on them.

## 7. Out of scope

- Rootkits, a compromised OS account, physical access.
- Server-side breaches (only local symptoms are visible).
- Cloud-only agents (web chat, hosted IDE) — they leave no local artifact.
- Agents inside containers, WSL, or remote SSH sessions in v0.1; reported as
  "not scanned".
- Enterprise fleet correlation; deferred to a self-hosted team mode.

## 8. Residual risk

| Risk after agenthound | Why it remains |
|---|---|
| A determined attacker edits the event log | hash chain makes it *detectable*, not impossible |
| A novel exfil channel with tiny payloads | volume/anomaly thresholds have a floor |
| Secrets already exfiltrated before install | rotation is the only remedy; product advises it |
| Legitimate-looking relay with a vendor-like domain | mitigated by inventory allowlists, not solved |
| User ignores the alert | UX problem, not a detection problem |
