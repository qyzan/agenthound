# ADR-0008 — Rules are detectors plus data, not a DSL

**Status:** accepted (2026-12-04) · **Date:** 2026-12-03

## Context

`docs/detection-spec.md` §3.1 defines an informal YAML grammar for rules: `on: event | sequence |
schedule`, a `match` map of field predicates with eight operators, ordered `steps` with `repeat`
and `absent`, `within`, `group_by`, `suppress_if`, `score`. §3.2–§3.4 give one example rule each.

The implementation that exists (`crates/detect/src/parser.rs`) is a parser plus an evaluator for
that grammar, with typed errors and a matcher. Spike T-095 implemented the two most demanding v0.1
rules — AI-EXF-014 (sequence, §3.3) and AI-CAN-001 (one event, three branches, visibility gates,
§3.5) — as plain Rust over TOML thresholds, and recorded which grammar constructs they used
(`spikes/rule-shape/README.md`).

Result: **13 constructs used, 9 unused** out of the grammar's surface, and four of the used ones are
not expressible in the grammar as written:

- `any_of` — the branch structure in §3.2 and §3.5 — has no production rule in §3.1 at all.
- `payload_contains` (`net.egress` branch of AI-CAN-001) is not in the predicate list.
- `requires_name_visibility` / `requires_plaintext` are eligibility *gates* over sensor capability;
  the grammar has no way to say "this branch exists only when a sensor can see names".
- `canary_label` is listed as a predicate, but it matches against a runtime registry, not a field
  value; the engine already carries it as a special case that "cannot match on its own".

Meanwhile the general machinery the grammar spends its design on — `matches`, `startswith`,
`not_in`, `gte`, `lte`, `exists`, `repeat`, `absent`, `schedule` — is used by neither rule. The
sequence rule needed one optional field and two ordered arms; the canary rule needed a `match` on
`kind` and two booleans.

## Decision

A rule is a **detector**: ordinary Rust code with a `fn feed(&Event) -> Option<Finding>`, and its
**data**: identifiers, tier, severity, score, `why`, and the numbers (thresholds, class lists,
allowlists) in a TOML file next to it. §3.1–§3.4 are withdrawn for the shipping rules.

- The rule table in §3.7 stays: it is the contract of which IDs exist, at which tier, and where
  each is defined. Only the authoring form changes.
- Numbers that rule authors tune live in TOML (`min_bytes_out`, `within_ms`, `secret_classes`,
  `allowed_dst`, `markers`), parsed with `deny_unknown_fields` so a typo is an error, not a silent
  default.
- Constructs with no v0.1 consumer (`repeat`, `absent`, `schedule`, five predicate operators) are
  dropped rather than specified ahead of use. A rule that needs a periodic aggregate adds that code
  where the aggregate lives; it does not need a grammar to host it.
- Every rule still ships a positive and a negative fixture (spec §8). The detector test file is the
  fixture: `cargo test -p detect --test rule_shape` is the shape for AI-EXF-014 and AI-CAN-001.

## Consequences

- `crates/detect/src/parser.rs` and its YAML matcher stop being the rule surface. Rule IDs, tiers and
  scores stay data; the parser is replaced by small detectors and TOML thresholds. That is a
  follow-up card, not part of this ADR.
- Two engine special cases disappear: `Predicate::CanaryLabel` becomes a registry lookup inside the
  canary detector, and `any_of` becomes a `match` on `kind`.
- What is lost: a non-engineer can no longer add a rule by editing YAML. That is accepted — the
  rules ship signed as data (ADR-0003), and the v0.1 set is small and security-critical enough to
  deserve tests a grammar cannot give them.
- What is also lost: a generic rule author cannot express a new detection without Rust. Accepted for
  v0.1; if third-party rules arrive, they get an interface designed for that, not this grammar.
