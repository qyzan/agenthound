# ADR-0007 — `matches` is a regular expression, searched unanchored

**Status:** accepted (2026-12-04) · **Date:** 2026-12-03

## Context

`docs/detection-spec.md` §3.1 is the normative grammar. It lists `matches` among the
predicate operators but never says what it matches: the grammar names the operator and
stops there, and the parser's own doc comment hedged with "Regex/glob match". Two
different languages would both satisfy the sentence as written, and the engine
implemented a third thing — `str::contains` — so `matches` silently meant "substring".

That is a real detection defect, not a style question: a rule author writing
`{ matches: "^/etc/(passwd|shadow)$" }` got a substring test, so
`/home/x/etc/shadow` and `/etc/shadow.bak` matched too. Rules that look precise were
answering a different question.

This ADR records the choice T-115 made. The spec text is deliberately left untouched:
it is normative, and the ADR is the place to propose its wording.

## Decision

`matches` takes a **regular expression**, evaluated as an **unanchored search** with the
`regex` crate (Rust's linear-time, backtracking-free engine), compiled once when the
rule is loaded.

- Anchors are explicit: `^` and `$` bind the pattern when a rule wants the whole value.
  Without them the pattern may match anywhere in the string, which keeps every existing
  rule that used a literal pattern behaving as it did (`matches: "PRIVATE KEY"` still
  finds it inside a body).
- `$` matches before a trailing line break and `.` does not match one: the pattern is a
  pattern over text, not over bytes.
- A pattern that does not compile is a **rule load error** (`PredicateError`, predicate
  `matches`, message `invalid pattern …`). A rule that cannot compile must not become a
  matcher that silently fires never.
- Non-string field values do not match, as before.

## Consequences

- Rules become expressive enough for the shapes §3.1 implies: alternation, character
  classes, anchors, repetition.
- Patterns are compiled once per rule, so matching stays cheap; the Rust regex engine is
  linear in the input and cannot be made to backtrack catastrophically, which matters for
  rule bundles that are data (ADR-0003) and may carry third-party patterns.
- Regex dialects differ: no lookaround or backreferences, so a pattern relying on them
  fails to compile and says so.
- Cost: `regex` (plus `regex-syntax`/`aho-corasick`/`memchr`) is a new dependency in
  `detect`, and patterns need escaping for literal dots (`\.`), which rule authors will
  get wrong at least once — now loudly, at load time.
- Rule bundles should declare the semantics with a `schema_version` when the spec is
  updated to match this ADR.

## Alternatives

- **Glob** — readable, but without anchors or alternation it cannot express
  `^/etc/(passwd|shadow)$`, and brace expansion would need another dependency; rules
  would still need a second operator for real patterns.
- **Keep substring matching** — the status quo; precise-looking rules silently over-match,
  which is the defect this ADR closes.
- **Full PCRE-style regex** — lookarounds and backreferences cost a backtracking engine and
  its worst-case behaviour; the linear-time engine is the right trade for rules that run on
  every event.
- **Two operators (`matches` = glob, `regex` = regex)** — more surface in the grammar for a
  distinction rule authors would misread; one operator with explicit anchors is simpler.
