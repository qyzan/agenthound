# ADR-0009 — how `core::Event` carries per-kind fields

- **Status:** accepted (2026-12-04)
- **Blocks:** T-132, T-133 — both unblocked by T-134/T-135
- **Related:** `docs/detection-spec.md` §1/§1.1, ARCHITECTURE §4, ADR-0002

## Context

`docs/detection-spec.md` §1 says fields are additive and consumers ignore unknown keys, and
§1.1 gives every kind its own key fields: `config.change` carries `file` and
`delta[{key, old, new}]`, `net.egress` carries `dst`, `bytes_out` and `dst_first_seen`,
`pkg.install` carries `manager` and `name`.

`crates/core/src/event/mod.rs` implements only the envelope: `id`, `prev`, `ts`, `mono`,
`kind`, `sensor`, `fidelity`, `proc`, `path`, `class`, `secret_refs`, `bytes`. Its own module
doc says per-kind extras "are added by the sensor cards that emit them", but the type has no
place for them: `serde_json::to_value(&event)` is what the store hashes and writes, so any
field not on the struct is dropped at append time. `serde_json::from_str::<Event>` on read
drops it again.

Consequences found while building T-129 and T-132:

- every sensor that knows a per-kind field (the net sensor's `dst`, the config sensor's
  `ConfigChange { key, old, new }`, the package sensor's `name`) loses it before storage;
- no shipped rule can fire on a stored row: AI-REL-001 needs `kind: config.change` with
  `file`/`keys`/`new_value`, AI-EXF-014 needs `bytes_out`/`dst_first_seen`, AI-MCP-001 the
  same, AI-SUP-003 `pkg.install`/`credential.access`/`net.egress`;
- the T-132 end-to-end card — a settings write must fire AI-REL-001 within 2 s — cannot be
  satisfied by any code path that exists.

There is a second, smaller mismatch: §1.1 names the config-change payload `delta[{key, old,
new}]`, while the shipped AI-REL-001 matches `keys:` and `new_value:` as flat fields
(`crates/detect/src/parser.rs` resolves dotted paths only). Either the rule data or the event
shape has to move; that choice belongs with this ADR, not with a card.

## Decision

**Option 1: one `extras` map, flattened into the event object — with four conditions.**

```rust
#[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
pub extras: BTreeMap<String, Value>,
```

The map is written through `Event::set_extra(&mut self, key: &str, value: Value)`, not by
hand, and the four conditions below are what makes it safe in *this* codebase.

1. **Envelope keys win, at insert time.** `set_extra` refuses `id`, `prev`, `ts`, `mono`,
   `kind`, `sensor`, `fidelity`, `proc`, `path`, `class`, `secret_refs`, `bytes` and `extras`
   itself. `serde(flatten)` merges the map into the same JSON object; a duplicate key would
   make `serde_json::to_value` keep one copy while replay hashes the line as stored, so the
   event would verify only by accident. A test writes every reserved key and expects the
   refusal.
2. **Redaction needs no walker change.** `Store::assert_redacted` calls
   `redaction_violation`, which serialises the whole event (`serde_json::to_string`) and scans
   the text for each known secret. Extras are inside that text already, so the cost written
   under option 1 during the proposal does not apply here. T-134 adds a fixture with a planted
   secret inside an extra and expects `StoreError::RedactionFailure`.
3. **The chain needs no change either.** `canonical`/`canonical_value` sort the serialised
   object's keys, and `replay` re-hashes the stored bytes rather than the current struct shape,
   so extras are covered by `id`. T-134 adds a seal + replay fixture with extras, and a replay
   of a line whose extra was edited must report `IdMismatch`.
4. **`config.change` carries both shapes.** `file` plus `delta[{key, old, new}]` as §1.1 says,
   plus the flat `keys[]` and `new_value` the shipped AI-REL-001 matches; §1.1 gains
   `keys`/`new_value` as the rule-facing summary. Only `delta` would need a resolver change —
   `resolve_field` walks mapping keys and has no index step, so no rule could read an array
   element. Only the flat fields would lose the old/new pairs §1.1 promises and T-133's Rust
   detector can iterate. `new_value` is the new value of the matched key (one endpoint key in
   practice). T-133 reads `delta` directly and the summary stops being load-bearing once the
   YAML engine is gone.

**Why not option 2 (typed optional fields).** It contradicts §1's additive promise: a new
sensor field becomes an edit to `core`, another `Option` on the type every crate derives over,
and another schema review. It does not even buy the safety it looks like, because `delta` and
`argv` would still be `Value`.

**Why not option 3 (payload enum per kind).** Strongest typing, but the store writes
`serde_json::to_value(&Event)` and replays `Event::deserialize(&Value)`, the IPC subscriber
serialises `Event` as the wire shape, and the rule resolver reads dotted JSON paths. A kind
enum perturbs all three plus the UI types, and `detect::run` keeps its JSON-shaped contract
until T-133 — the cost buys nothing the engine can use.

## Consequences

- Any sensor can attach a per-kind field (T-134) without touching chain, redaction or IPC code,
  and the wire shape stays the flat one §1 describes.
- An event without extras serialises byte-identically to today (the key is skipped), so stored
  rows, fixtures and golden payloads stay compatible.
- `config.change` is produced by wiring `sensor-config` and `compute_diff` into the run loop
  (T-135); T-132 then asserts one sink line within 2 s, and T-133 follows.
- A reserved-key attach is a programming error caught by a test, not by `append`. Sensors must
  use `set_extra`, so the guard cannot be bypassed by struct literal construction in new code.
