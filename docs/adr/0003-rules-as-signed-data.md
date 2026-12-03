# ADR-0003 — Detection rules are signed data, not compiled code

**Status:** accepted · **Date:** 2026-11-30

## Context

The threat landscape for AI agents changes monthly: new relays, new model families,
new package ecosystems. If every detection change required a binary release, the tool
would be stale within weeks and users would be running a monitor that no longer
recognises current attacks.

## Decision

Rules live in YAML under `rules/`, loaded at runtime, shipped as a signed bundle that
is versioned independently of the binary.

- Rules are declarative (match predicates, sequences), with no arbitrary code.
- Bundles are signed with an offline key; a bad signature means "keep the last known
  good bundle", never "load anyway".
- Each rule carries `id`, `title`, `tier`, `severity`, `why`, and `references`.
- CI rejects a rule without both a positive and a negative fixture.

## Consequences

- New detections ship in hours without a release, including by users who can write
  their own local rules.
- The rule language becomes a public API: breaking it needs a migration path and a
  `schema_version`.
- Security review shifts to the bundle pipeline (signing, rotation, revocation),
  which is smaller and easier to audit than the binary.
- Cost: the engine must stay expressive enough (sequences, negation, allowlists) or
  rules become brittle.

## Alternatives

- **Compile rules into the binary** — safest, but stale; a release per IoC is not
  viable.
- **Downloadable scripts** — maximum expressiveness, unacceptable trust model.
- **Hardcoded heuristics with config thresholds** — tunable but not extensible, and
  users cannot contribute detections.
