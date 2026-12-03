# Spike T-095 — two rules as plain Rust detectors, and what the grammar was for

Question the card asks: implement AI-EXF-014 (§3.3, sequence) and AI-CAN-001 (§3.5, one event,
three branches, visibility gates) **without** the YAML DSL, over TOML thresholds, then name which
constructs of the §3.1–§3.4 grammar were actually used. If nothing needed the DSL, an ADR replaces
the grammar with "detectors + data".

Evidence: `crates/detect/tests/rule_shape.rs` (both detectors, positive and negative per rule),
thresholds in `spikes/rule-shape/ai-exf-014.toml` and `ai-can-001.toml`.

```bash
cargo test -p detect --test rule_shape     # 5 tests
```

## The two detectors, in numbers

| | AI-EXF-014 | AI-CAN-001 |
|---|---|---|
| Shape | state machine: one armed read, then one egress | stateless predicate over one event |
| Rust lines (detector + thresholds) | ~95 | ~55 |
| Thresholds (TOML) | 4 numbers, 2 lists | 2 numbers, 1 list, 2 booleans |
| Fixtures | 1 positive, 6 negative cases | 3 positive (dns/sni/payload), 4 negative |

## Construct table

`used` = this rule needed it; `code` = what it became in a plain detector.

| §3 construct | EXF-014 | CAN-001 | Code | Verdict |
|---|---|---|---|---|
| `id`, `title`, `tier`, `severity`, `score`, `why`, `references` | yes | yes | TOML keys + a `Finding` struct; `title`/`why`/`references` are display data | **data**, not grammar |
| `on: event` | — | yes | a `fn feed(&Value) -> Option<Finding>` | **code** |
| `on: sequence` | yes | — | one `armed: Option<Armed>` field, fed in order | **code** |
| `steps` (ordered list) | yes | — | two `match` arms (`file.read`, `net.egress`) | **code** |
| `within: 120s` | yes | — | `within_ms` compared to the event's `mono` | **data** |
| `group_by: session` | yes | — | session equality on the armed read | **code** |
| `where:` predicates | yes | yes | plain `if` on the field | **code** |
| predicate `gt` | yes | — | `bytes_out > min_bytes_out` | **data** |
| predicate `in` (list) | yes | — | `secret_classes.contains(&class)` | **data** |
| bare scalar (`dst_first_seen: true`) | yes | — | `== true` | **code** |
| `suppress_if` + `allowlist.agent_endpoints` | yes | — | `allowed_dst.contains(&sni)` | **data** |
| **`any_of`** (three branches) | — | yes | `match` on `kind` | **code** — *missing from §3.1's grammar*, present only in examples |
| **`canary_label`** predicate | — | yes | `carries_marker(name)` against the local registry | **code** — needs the registry, not a field read |
| **`payload_contains`** | — | yes | `payload.contains(marker)` | **code** — *not in §3.1's predicate list at all* |
| **`requires_name_visibility`** | — | yes | `if self.t.name_visibility` before the branch | **data gate** — *not in §3.1* |
| **`requires_plaintext`** | — | yes | `if self.t.plaintext_visibility` | **data gate** — *not in §3.1* |
| `predicate eq` on a string | yes | yes | `==` | **code** |
| dotted field paths (`dst.sni`) | yes | yes | `event["dst"]["sni"]` | **code** |
| `predicate matches` (regex) | no | no | — | unused |
| `predicate startswith` / `not_in` / `gte` / `lte` / `exists` | no | no | — | unused |
| `steps.repeat: true` | no | no | — | unused |
| `steps.absent: true` | no | no | — | unused |
| `on: schedule` + `every: 6h` | no | no | — | unused |

Counted: **13 constructs used, 9 unused**. Four of the used ones are not in the grammar as written
(`any_of`, `canary_label` is listed but as a predicate, `payload_contains`, the two `requires_*`
gates), and the biggest branch structure in the spec (`any_of` in §3.2 and §3.5) has no grammar
rule at all.

## What the YAML grammar bought, and what it cost

- Nothing these two rules needed exists only in the DSL. The sequence rule — the most complex shape
  in v0.1 — is one optional field and an ordered `match`; the canary rule is a `match` over `kind`
  with two capability checks.
- The DSL's general machinery (`matches`, `startswith`, `not_in`, `gte`, `lte`, `exists`, `repeat`,
  `absent`, `schedule`) is used by neither rule. A parser, an evaluator, a canary-registry hook into
  the evaluator, and typed errors for those constructs are cost without a consumer in v0.1.
- Conversely the DSL cannot express the parts that made these rules subtle: `any_of`, matching a
  name against a *local runtime registry*, and "this branch exists only if a sensor can see names".
  Each needed engine-level special-casing (there is already a `Predicate::CanaryLabel` variant that
  "cannot match on its own").

## Decision

Adopt **detectors + data** and withdraw the §3.1–§3.4 grammar for the shipping rules:
[ADR-0008](../adr/0008-detectors-plus-data.md) (proposed). The rule table stays (IDs, tiers, titles,
`why`), the numbers move to TOML next to the detector, and each rule ships with a positive and a
negative fixture (§8). Constructs the DSL had but v0.1 does not use are dropped rather than
specified ahead of a consumer; a rule that later needs `schedule` adds that code where it lives.

Not done in this turn: the spec text is untouched. Withdrawing §3.1–§3.4 is the ADR's job to accept,
and editing the normative spec in the same turn as the spike that argues for it would make the
argument unfalsifiable.

## Limits

- Two rules, not all ten v0.1 rules. AI-REL-001's `match` with file globs and `new_value_not_in` was
  read but not implemented; it exercises `in`/`not_in` on a list, which is the same shape.
- The detectors are spike code: no interleaving replay, no episode re-arming, no scoring beyond the
  fixed `score`, and `mono` is milliseconds in the fixture (the product uses nanoseconds).
- The canary registry stands in as a literal list, with the same one rule the product needs: the
  marker is compared as a whole label, never stored in the event.
