// The Calm palette and scales (M8, drawn in `docs/design/calm/`). This file is the only place a
// colour, size or radius is written down: components read `theme(name)` and never a hex
// (`docs/design.md`). Dark is the default (§3, decided 2026-12-05).

export type ThemeName = "dark" | "light";

/** A severity colour: the tag/hero tone, its label, and the icon that goes with the word. */
export interface Accent {
    bg: string;
    border: string;
    text: string;
    icon: string;
}

export interface Theme {
    name: ThemeName;
    /** The page behind everything. */
    ground: string;
    /** Cards and panels on the ground. */
    surface: string;
    /** A card inside a card (agent tile, fix row, diff block). */
    raised: string;
    border: string;
    text: string;
    textSecondary: string;
    /** Placeholders, disabled controls and control outlines: quieter than secondary, still 4.5:1. */
    textMuted: string;
    link: string;
    /** The focus ring colour; the ring itself is `focusRing`. */
    focus: string;
    warn: Accent;
    critical: Accent;
    high: Accent;
    ok: Accent;
    diffRemoved: { bg: string; text: string };
    diffAdded: { bg: string; text: string };
    primaryButton: { bg: string; text: string };
}

/** `docs/design/calm/B-Overview-Dark.html`, `B-Incident-Dark.html`. */
export const dark: Theme = {
    name: "dark",
    ground: "#141517",
    surface: "#1C1D21",
    raised: "#202125",
    border: "#2E3036",
    text: "#ECECEA",
    textSecondary: "#A6ABB4",
    textMuted: "#8B909A",
    link: "#8FB0FF",
    focus: "#8FB0FF",
    warn: { bg: "#2A2112", border: "#5A4520", text: "#F4C26B", icon: "#F4C26B" },
    critical: { bg: "#33191A", border: "#3A1B19", text: "#FFB3AA", icon: "#FF7A6B" },
    high: { bg: "#2A2112", border: "#5A4520", text: "#F4C26B", icon: "#E0A23A" },
    ok: { bg: "#15291E", border: "#2BB39F", text: "#8FE0AE", icon: "#2BB39F" },
    diffRemoved: { bg: "#33191A", text: "#FFB3AA" },
    diffAdded: { bg: "#15291E", text: "#8FE0AE" },
    primaryButton: { bg: "#ECECEA", text: "#141517" },
};

/** `docs/design/calm/B-Overview.html`, `B-Incident.html`. */
export const light: Theme = {
    name: "light",
    ground: "#F4F4F1",
    surface: "#FFFFFF",
    raised: "#F6F6F3",
    border: "#E4E4DF",
    text: "#1B1D21",
    textSecondary: "#4D535D",
    textMuted: "#5F6670",
    link: "#2648B5",
    focus: "#2F5BD3",
    warn: { bg: "#FFF7EB", border: "#F0D9B0", text: "#8A5300", icon: "#9A5B00" },
    critical: { bg: "#FDF0EF", border: "#FDE8E6", text: "#9B1C12", icon: "#C4281C" },
    high: { bg: "#FCE7C3", border: "#F0D9B0", text: "#8A5300", icon: "#C27A00" },
    ok: { bg: "#EEF8F1", border: "#0F766E", text: "#0B5E57", icon: "#0F766E" },
    diffRemoved: { bg: "#FDF0EF", text: "#9B1C12" },
    diffAdded: { bg: "#EEF8F1", text: "#155A2E" },
    primaryButton: { bg: "#1B1D21", text: "#FFFFFF" },
};

export const THEMES: Record<ThemeName, Theme> = { dark, light };

export function theme(name: ThemeName): Theme {
    return THEMES[name];
}

/** Manrope for headings, Inter for body, JetBrains Mono for paths, ids and diffs (T-167 ships them). */
export const type = {
    family: {
        heading: "Manrope, system-ui, sans-serif",
        body: "Inter, system-ui, sans-serif",
        mono: '"JetBrains Mono", ui-monospace, monospace',
    },
    weight: { regular: 400, medium: 500, semiBold: 600, bold: 700, heavy: 800 },
    /** rem, smallest first; `display` is the incident title, `title` the verdict. */
    size: {
        display: "2rem",
        title: "1.6rem",
        heading: "1.15rem",
        body: "0.95rem",
        small: "0.875rem",
        micro: "0.8rem",
        tiny: "0.78rem",
    },
    lineHeight: { tight: 1.2, normal: 1.5 },
    letterSpacing: { tight: "-0.015em", wide: "0.06em" },
} as const;

/** rem, one step at a time; `xxl` is a page's breathing room, `xs` a gap inside a row. */
export const spacing = {
    none: "0",
    xs: "0.25rem",
    sm: "0.5rem",
    md: "0.75rem",
    lg: "1rem",
    xl: "1.5rem",
    xxl: "2rem",
    xxxl: "3rem",
} as const;

export const radius = {
    sm: "0.4rem",
    md: "0.6rem",
    lg: "0.75rem",
    xl: "1rem",
    pill: "2rem",
} as const;

/** Every control is at least this tall: 2.75rem = 44 px (§6, pointer targets). */
export const controlHeight = "2.75rem";

/** §6's ring: `outline: <width> solid <theme.focus>; outline-offset: <offset>`. In rem (0.1875 rem =
 * 3 px at 16 px) so it grows with the text at 200 % zoom instead of shrinking against it. */
export const focusRing = { width: "0.1875rem", offset: "0.125rem" } as const;

export interface ContrastPair {
    /** Stable label, printed by the test so a failure names the pairing. */
    label: string;
    fg: string;
    bg: string;
    /** Large text (≥ 24 px, or ≥ 18.66 px bold) may sit at 3:1 (§1.4.3). */
    large?: boolean;
}

/** Every text-on-background pair the components will actually use, for the contrast test. */
export function contrastPairs(t: Theme): ContrastPair[] {
    const pairs: ContrastPair[] = [
        { label: "text on ground", fg: t.text, bg: t.ground },
        { label: "text on surface", fg: t.text, bg: t.surface },
        { label: "text on raised", fg: t.text, bg: t.raised },
        { label: "secondary on ground", fg: t.textSecondary, bg: t.ground },
        { label: "secondary on surface", fg: t.textSecondary, bg: t.surface },
        { label: "secondary on raised", fg: t.textSecondary, bg: t.raised },
        { label: "muted on ground", fg: t.textMuted, bg: t.ground },
        { label: "muted on surface", fg: t.textMuted, bg: t.surface },
        { label: "muted on raised", fg: t.textMuted, bg: t.raised },
        { label: "link on ground", fg: t.link, bg: t.ground },
        { label: "link on surface", fg: t.link, bg: t.surface },
        { label: "primary button label", fg: t.primaryButton.text, bg: t.primaryButton.bg },
        { label: "removed line", fg: t.diffRemoved.text, bg: t.diffRemoved.bg },
        { label: "added line", fg: t.diffAdded.text, bg: t.diffAdded.bg },
    ];
    const accents: Array<[string, Accent]> = [
        ["warn", t.warn],
        ["critical", t.critical],
        ["high", t.high],
        ["ok", t.ok],
    ];
    for (const [name, accent] of accents) {
        pairs.push({ label: `${name} text`, fg: accent.text, bg: accent.bg });
    }
    return pairs;
}

/** The custom properties `theme.css` declares, so the stylesheet and this file cannot drift apart
 * (`theme_css.test.ts` compares them). Names are `--ah-<token>`. */
export function cssScaleVariables(): Record<string, string> {
    return {
        "--ah-font-heading": type.family.heading,
        "--ah-font-body": type.family.body,
        "--ah-font-mono": type.family.mono,
        "--ah-focus-width": focusRing.width,
        "--ah-focus-offset": focusRing.offset,
        "--ah-radius-sm": radius.sm,
        "--ah-radius-md": radius.md,
        "--ah-radius-lg": radius.lg,
        "--ah-radius-xl": radius.xl,
        "--ah-radius-pill": radius.pill,
    };
}

export function cssVariables(t: Theme): Record<string, string> {
    return {
        "--ah-ground": t.ground,
        "--ah-surface": t.surface,
        "--ah-raised": t.raised,
        "--ah-border": t.border,
        "--ah-text": t.text,
        "--ah-text-secondary": t.textSecondary,
        "--ah-text-muted": t.textMuted,
        "--ah-link": t.link,
        "--ah-focus": t.focus,
        "--ah-warn-bg": t.warn.bg,
        "--ah-warn-border": t.warn.border,
        "--ah-warn-text": t.warn.text,
        "--ah-warn-icon": t.warn.icon,
        "--ah-critical-bg": t.critical.bg,
        "--ah-critical-border": t.critical.border,
        "--ah-critical-text": t.critical.text,
        "--ah-critical-icon": t.critical.icon,
        "--ah-high-bg": t.high.bg,
        "--ah-high-border": t.high.border,
        "--ah-high-text": t.high.text,
        "--ah-high-icon": t.high.icon,
        "--ah-ok-bg": t.ok.bg,
        "--ah-ok-border": t.ok.border,
        "--ah-ok-text": t.ok.text,
        "--ah-ok-icon": t.ok.icon,
        "--ah-diff-removed-bg": t.diffRemoved.bg,
        "--ah-diff-removed-text": t.diffRemoved.text,
        "--ah-diff-added-bg": t.diffAdded.bg,
        "--ah-diff-added-text": t.diffAdded.text,
        "--ah-primary-bg": t.primaryButton.bg,
        "--ah-primary-text": t.primaryButton.text,
    };
}
