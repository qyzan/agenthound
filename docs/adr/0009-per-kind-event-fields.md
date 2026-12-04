# ADR-0009 — how `core::Event` carries per-kind fields

- **Status:** proposed (2026-12-04)
- **Blocks:** T-132, T-133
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

## Decision (proposed)

Not yet decided. The options, with what each costs:

1. **A `#[serde(flatten)] extras: BTreeMap<String, Value>` on `Event`.** Matches §1's
   "additive fields" rule literally and keeps one type. Cost: the chain hash then covers
   whatever a sensor puts in the map, so redaction (`assert_redacted`) must walk it, and
   `canonical()` already serialises the flattened map, so stored rows stay verifiable.
2. **Typed optional fields per kind (`dst`, `delta`, `argv`, …) on `Event`.** A closed,
   reviewable schema; the redaction walker stays small. Cost: §1's additive promise becomes
   "add a field per kind" — every new sensor edits `core`.
3. **A `kind` payload enum with one variant per kind.** Strongest typing, and a rule can only
   read fields the kind defines. Cost: the largest change, and every consumer that treats an
   event as a JSON object (the IPC subscriber, the store payload) has to be reshaped.

Whichever wins also has to settle the config-change payload: `delta[{key, old, new}]` as §1.1
says, with AI-REL-001 rewritten to read `delta`, or flat `keys`/`new_value` with §1.1 amended.
The spec is normative, so the first is the default unless this ADR says otherwise.

## Consequences

Until this is accepted and implemented, `detect::run` runs over rows that can only match rules
written against envelope fields (`kind`, `path`, `class`, `bytes`, `proc`, `sensor`,
`fidelity`), and T-132/T-133 stay blocked. A follow-up card has to wire the config sensor
(and its `compute_diff`) into the daemon run loop as the producer of `config.change`.
