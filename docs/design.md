# The look: Calm

The window is called *Calm* (M8, chosen 2026-12-05 from the design canvas): quiet surfaces, one
tone per severity, and the thing that matters — the verdict — as a single hero. Dark is the
default; light is the same design in daylight. Behaviour and copy still come from
`docs/desktop.md`; this page only says how it looks.

The reference artboards (Home and Incident, dark and light) were canvas files — sample data,
canvas runtime, no app code — and are kept with the authors' local notes, not in this repository.
What they settled is in the tokens and the component inventory below.

## Tokens

Every colour, size and radius lives in `ui/src/theme/tokens.ts`; a component reads a token and never
a hex. `theme.css` declares those values as `--ah-*` custom properties on `:root[data-theme="dark"]`
and `:root[data-theme="light"]` (dark is also the bare `:root`), and a test keeps the stylesheet
equal to the tokens. `App` sets `data-theme` from `app.theme`; `system` follows
`prefers-color-scheme` live. Manrope, Inter and JetBrains Mono ship as local variable `woff2` with
their OFL licences in `ui/src/assets/fonts/` — the CSP forbids a remote origin (§1).

| Token | Dark | Light | Use |
|---|---|---|---|
| `ground` | `#141517` | `#F4F4F1` | the page |
| `surface` | `#1C1D21` | `#FFFFFF` | cards and panels |
| `raised` | `#202125` | `#F6F6F3` | a card inside a card |
| `border` | `#2E3036` | `#E4E4DF` | hairlines |
| `text` | `#ECECEA` | `#1B1D21` | body and headings |
| `textSecondary` | `#A6ABB4` | `#4D535D` | labels, metadata |
| `link` | `#8FB0FF` | `#2648B5` | links and quiet actions |
| `focus` | `#8FB0FF` | `#2F5BD3` | ring, `focusRing` 0.1875 rem / 0.125 rem offset |
| `warn` | `#2A2112` / `#5A4520` / `#F4C26B` | `#FFF7EB` / `#F0D9B0` / `#8A5300` | verdict needs attention |
| `critical` | `#33191A` / `#3A1B19` / `#FFB3AA` / `#FF7A6B` | `#FDF0EF` / `#FDE8E6` / `#9B1C12` / `#C4281C` | critical |
| `high` | as `warn` | `#FCE7C3` / `#F0D9B0` / `#8A5300` / `#C27A00` | high |
| `ok` | `#15291E` / `#2BB39F` / `#8FE0AE` | `#EEF8F1` / `#0F766E` / `#0B5E57` | running, resolved |
| `diffRemoved` / `diffAdded` | `#33191A` on `#FFB3AA` / `#15291E` on `#8FE0AE` | `#FDF0EF` on `#9B1C12` / `#EEF8F1` on `#155A2E` | config diffs |
| `primaryButton` | `#ECECEA` on `#141517` | `#1B1D21` on `#FFFFFF` | the one action |

Severity accents carry `bg`, `border`, `text` and `icon`; the icon repeats the word, never replaces
it (§6). Type: Manrope for headings, Inter for body, JetBrains Mono for paths, ids and diffs —
`type.size` runs `tiny` 0.78 rem to `display` 2 rem, `type.weight` 400–800. Space: `spacing.xs` to
`xxxl` (0.25–3 rem), `radius.sm` to `pill`, controls at least `controlHeight` (2.75 rem).

`npm --prefix ui test -- theme_contrast` measures every declared text pair with WCAG relative
luminance (4.5:1, or 3:1 for large text) in both themes. A palette is not accepted on how it looks
on the canvas alone.

## Components

One vocabulary across screens; each is a component the cards build, not a page-specific copy.

| Component | Where | Notes |
|---|---|---|
| Verdict hero | Home | one tone (`warn`/`critical`/`ok`), a headline in plain words, one primary action, a count of what is waiting |
| Posture ring | Home | score in the ring, caption in words (*fair*), never a bare number |
| Fix row | Home | `+N` points, the fix in words, *Show me* |
| Agent card | Home, Agents | name, version, running/idle/shadow state with icon + word |
| Story step | Incident | time, dot in the severity colour, what happened in one line |
| Diff block | Incident | mono, removed line on `diffRemoved`, added on `diffAdded` |
| Action panel | Incident | the fix as the primary button, *It was me* beside it, quiet *Remind me in an hour* |
| Severity tag | Incident, Timeline | icon + word + accent colour, never colour alone |
| Capability row | Doctor | the capability and its state as a named pill, *Sees* / *Cannot see*, the fix copyable |
| Gap marker | Activity | a hatched `role="note"` headed *Blind period*: the reason and duration in words |
| Setting row | Settings | one key per row, the effective value and `source:` always on screen (§3.1 rule 1) |
| Wizard step | First run | one card per step, numbered progress, real buttons (*Back*, *Skip*, *Next*) |

Built: Home (T-169), Incident (T-170), Activity and Agents (T-171), Doctor, Settings and the wizard
(T-172). The shell (T-168), palette (T-166) and theming (T-167) are in place; Health and the audit
tail follow in T-173/T-174.
