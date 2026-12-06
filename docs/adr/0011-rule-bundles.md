# ADR-0011 — rule bundles: channels, source, signature, keep-last-good

- **Status:** accepted (2026-12-06) — user decision (backlog T-231; "rule-bundle signing
  infrastructure" leaves *Not planned yet*)
- **Unblocks:** T-232
- **Related:** ADR-0003 (rules are signed data), ADR-0002 (metadata only), ARCHITECTURE
  §10.2 (egress), §11.8 (no hidden network calls), §15 (update integrity), §16 (`rule
  bundle bad signature`), [`docs/detection-spec.md`](../detection-spec.md) §8 steps 5–6,
  [`docs/desktop.md`](../desktop.md) §3 (`rules.channel`), [`docs/stack.md`](../stack.md)

## Context

ADR-0003 decided that detection rules are signed data, shipped as a bundle versioned
independently of the binary, and that "a bad signature means *keep the last known good
bundle*, never *load anyway*". ARCHITECTURE §16 repeats that behaviour and §15 names the
key ("rules bundle signed with an offline key"); detection-spec §8 steps 5–6 are *sign* and
*ship, keep last good*.

What exists today:

- `rules.channel` is in the settings schema: `RulesChannel { Stable (default), Beta,
  Pinned }`, printed by `docs/desktop.md` §3 as *Rules channel (stable / beta / pinned)*.
  Nothing reads it, and no doc says what the three words mean.
- Rules ship inside the binary under `rules/` (`serde_yaml_ng`, `rules/detection/*.toml`,
  `rules/agents/*.toml`, the fixture harness of detection-spec §8). There is no fetch, no
  bundle format, no signature and no stored bundle.
- The daemon's only egress today is the declared sinks plus the optional heartbeat
  (`crates/alert` posts with `reqwest` + rustls). ARCHITECTURE §10.2 calls the rules bundle
  URL the third and last entry on that list, and §11.8 promises "the app fetches the rule
  bundle and nothing else".

T-232 has to make `rules.channel` real, and the change needs a decision first: it adds a
network call, a signing key and a second source of rules. This ADR is that decision. It
does not change any code; T-232 implements it.

## Decision

### 1. Bundle format

One document, one GET. The envelope is JSON:

```json
{
  "schema": "agenthound.rules/v1",
  "body": "<the bundle document, as a string>",
  "signature": "<base64 Ed25519 over the body's exact bytes>",
  "key_id": "ah-rules-1"
}
```

`body` is the canonical bytes: verification and hashing run over that string exactly as
received, never over a re-serialized structure. The body is JSON too:

```json
{
  "channel": "stable",
  "version": 20261205,
  "issued_at": "2026-12-05T00:00:00Z",
  "rules": [
    { "id": "AI-REL-001", "path": "detection/AI-REL-001.toml", "sha256": "…", "toml": "…" }
  ]
}
```

- `version` is an integer that increases with every publication **per channel**; it orders
  bundles, `issued_at` is for display only. A bundle whose `version` is not greater than the
  stored one is refused (a replayed old bundle must not roll an IOC back).
- Each `rules[]` entry carries the rule's TOML inline plus the sha256 of those bytes, so a
  bundle is self-contained and a rule cannot be swapped after signing.
- Limits, so one document cannot become a memory problem: response ≤ 2 MiB, ≤ 500 rules,
  each rule ≤ 64 KiB. Over the limit is a refused bundle, not a partial load.
- Anything unparsable, an unknown `schema`, a rule that fails the §8 fixture-free validation
  the daemon already does at load, or a `sha256` mismatch is a **refused bundle**: the whole
  document is discarded, never half-applied.

### 2. Channels

`rules.channel` names which publication a run follows:

| value | meaning |
|---|---|
| `stable` (default) | the newest bundle promoted to stable: rules that passed §8 review, the fixture harness and the false-positive corpus |
| `beta` | the same pipeline before promotion: newest published bundle, for users who want new detections early; same signature, same schemas |
| `pinned` | **no fetch at all.** The daemon keeps the bundle it has — the one shipped in its `rules/` directory, or the last good one it already fetched — and ignores publications until the key says `stable` or `beta` again |

`pinned` means "this run does not update itself", which is implementable with the schema as
it stands and is what an air-gapped or change-controlled install needs. Pinning to an
explicit version would need a new settings key (`rules.pinned_version`) and a schema change;
that is deliberately **not** in v0.1 and would be its own card if a user asks for it.

Switching channel takes effect at the next fetch attempt. Switching **to** `pinned` stops
pending fetches at once, and a bundle that arrives after the switch is not applied: the
key that was written last wins, as with every other setting (§3.1 rule 1).

### 3. Source

```
GET https://rules.agenthound.dev/v1/<channel>/bundle.json
```

- HTTPS only, through the sink client already in the tree (`reqwest`, blocking, rustls):
  one HTTP client for every egress, one TLS implementation (docs/stack.md).
- No query string, no cookies, no identifiers, no `Referer`; `Accept:
  application/json` and `User-Agent: agenthoundd/<version>`. The URL carries the channel and
  nothing about the machine.
- Redirects are followed only within `rules.agenthound.dev`, at most two; anything else is a
  refused fetch.
- The fetch is the app's **only** network call besides the declared sinks and the heartbeat
  (§10.2, §11.8). There is no telemetry, no update check of any other kind, and the bundle
  request never carries an alert or a machine identifier.

### 4. Signature

- Ed25519 over the `body` bytes, verified with `ring::signature::ED25519` — `ring` is
  already in the dependency tree through rustls, so a bundle signature adds no new crate to
  download or audit (docs/stack.md).
- Public keys are compiled into the binary as `key_id → 32-byte key`. v0.1 ships one,
  `ah-rules-1`. An envelope naming an unknown or revoked `key_id` is refused.
- The private key is held offline and used only by the publishing pipeline; it is never on a
  networked host (§15, detection-spec §8 step 5).
- Rotation: a new `key_id` ships in a binary release **before** the first bundle signed with
  it, and the old id stays in the binary until two releases after the last bundle signed
  with it. Revocation is removing an id from the binary.
- A bundle signed by a key this build does not know is refused **and reported** — the user
  sees that their copy is older than the channel, not a silent fall back to the shipped rules.

### 5. Keep last good

- The stored bundle lives with the other runtime files: `$XDG_DATA_HOME/agenthound/rules/`,
  `bundle.json` (the envelope as received) and `meta.json` (channel, version, issued_at,
  key_id, sha256, fetched_at).
- Writes are atomic: a temporary file in the same directory, flushed, then renamed over the
  old one. A bundle is stored only after it verifies, parses and loads, so the files on disk
  are always a bundle this daemon accepted.
- Any refusal — signature, unknown key, schema, size, rule validation, version not newer —
  leaves both files untouched: the run keeps using the last known-good bundle, and a fresh
  install keeps using the one shipped in `rules/`.
- Fallback order for a run: stored bundle (if it loads) → shipped `rules/` directory. A
  corrupt or missing store is never fatal; it is a Doctor row, not a stopped daemon.
- What the user sees: Settings shows the channel and the bundle's date; `doctor.report`
  carries a `rules-bundle` row (source: stored/shipped, version, date, or the refusal
  reason); a refusal raises one notice the first time it happens, not one per attempt
  (§16's `rule bundle bad signature` row).

### 6. Cadence and the cord

- One attempt at start (after the daemon is serving), then at most once every 24 h per run.
  No polling, no wakeup cost: the attempt is scheduled like the heartbeat, on the loop's
  existing timer.
- `alerts.no_egress` (the cord, `--no-egress`) turns the fetch off with the sinks and the
  heartbeat: a user who cut the cord did not ask for a bundle download either. The fetch
  also stops while `rules.channel` is `pinned`.
- A failed fetch (offline, 5xx, timeout) is not an error state: the daemon keeps its bundle
  and retries at the next 24 h slot. Only a bundle that arrives and is **refused** is
  reported as degraded, because that is a signature or publication problem, not the network.

### 7. Not in this ADR

- Local, user-authored rules (ADR-0003 allows them) stay a separate, config-dir feature: a
  bundle never overrides a local rule with the same id, and precedence between the two is
  not part of the bundle pipeline, so v0.1 does not need it.
- IOC feeds and any second data channel (backlog *Not planned yet*).
- Bundle signing tools and CI steps (`xtask`) — the publishing side, T-232's Verify only
  needs a test key.

## Consequences

- `rules.channel` stops being a decorative schema value: each value has one behaviour, and
  `pinned` is a real air-gap switch.
- The daemon gains exactly one new egress, declared in §10.2 and gated by the cord, and one
  new on-disk file pair that has to survive crashes (atomic rename, validate before store).
- Key custody becomes an operational task: one offline key, a rotation procedure, and the
  rule that a new `key_id` ships a release earlier than its first bundle.
- A refused bundle is visible in Settings, Doctor and one notice; the run never silently
  keeps stale rules while claiming the channel is current.
- Rule freshness no longer needs a binary release, which is the point of ADR-0003.
- Cost: the bundle path is a new trust boundary to test — signature, schema, size, replay,
  rotation — and T-232's fixture set is where that test lives.

## Alternatives

- **A detached `.sig` file** next to `bundle.json`: two requests, so a torn pair is a
  routine failure. Rejected for the envelope in §1 — one document, exact bytes.
- **Sign the rule files individually**: more granular, more requests, and a bundle can no
  longer say "these rules, this version" in one verifiable unit. Rejected.
- **`ed25519-dalek` or `minisign`** for verification: a second crypto crate (or a second key
  format) for a signature `ring` already implements and the binary already carries through
  rustls. Rejected unless `ring` is dropped from the tree.
- **No fetch — embed rules only**: what ships today; stale within weeks, which ADR-0003
  rejected, and a publish a week later would still be a release per IOC.
- **Push bundles from the alert channel**: turns a data feed into a command channel and
  needs credentials per install. Rejected.
- **`pinned` = an explicit version key**: more expressive, needs a schema change and a UI
  control this milestone does not have. Deferred, not refused — see §2.
