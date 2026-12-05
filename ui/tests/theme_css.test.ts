import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { THEMES, cssScaleVariables, cssVariables } from "../src/theme/tokens";

// T-167/T-175: the stylesheet is what the window actually wears, so these tests put it in the
// document and read the value the cascade resolves. The old one searched for a selector and read
// its declarations up to the first `}`, so it passed on NEW-1: a dark block nested inside `:root`,
// which CSS reads as `:root :root[…]` — never matched, every `--ah-*` empty, the window unstyled.

// Vitest runs from `ui/`, so the paths are the project's.
const root = process.cwd();
const css = readFileSync(join(root, "src/theme/theme.css"), "utf8");

/** The `--ah-*` names a sheet declares, once each. */
function names(sheet: string): string[] {
    return [...new Set([...sheet.matchAll(/(--ah-[a-z-]+)\s*:/g)].map((match) => match[1]))];
}

function stripComments(sheet: string): string {
    return sheet.replace(/\/\*[\s\S]*?\*\//g, "");
}

/** Brace depth at `index`: a declaration the root can see sits at depth 1. */
function depthAt(sheet: string, index: number): number {
    let depth = 0;
    for (let i = 0; i < index; i += 1) {
        if (sheet[i] === "{") depth += 1;
        else if (sheet[i] === "}") depth -= 1;
    }
    return depth;
}

/** The `--ah-*` declarations a nested rule holds: they apply to `:root`'s descendants, never to
 * `:root` itself, so the window sees none of them. */
function nestedDeclarations(sheet: string): string[] {
    const text = stripComments(sheet);
    return [...text.matchAll(/(--ah-[a-z-]+)\s*:/g)]
        .filter((match) => depthAt(text, match.index ?? 0) > 1)
        .map((match) => match[1]);
}

/** Theme selectors that do not start a top-level rule: written inside another rule they read as
 * `:root :root[…]`, so they can only match a descendant of the root, never the root. */
function themeSelectorsBelowTopLevel(sheet: string): string[] {
    const text = stripComments(sheet);
    return [...text.matchAll(/:root\[data-theme="[a-z]+"\]/g)]
        .filter((match) => depthAt(text, match.index ?? 0) > 0)
        .map((match) => match[0]);
}

/** What the window reads: the sheet in the document, `data-theme` as the shell sets it (`null` is
 * the attribute-less root a fresh window starts on). jsdom 31 resolves custom properties, so these
 * are the values the cascade hands the window, not the text that should produce them. */
function resolvedVariables(theme: string | null, sheet: string = css): Record<string, string> {
    const element = document.documentElement;
    if (theme === null) element.removeAttribute("data-theme");
    else element.dataset.theme = theme;
    const style = document.createElement("style");
    style.textContent = sheet;
    document.head.append(style);
    const computed = getComputedStyle(element);
    const values: Record<string, string> = {};
    for (const name of names(sheet)) values[name] = computed.getPropertyValue(name).trim();
    style.remove();
    element.removeAttribute("data-theme");
    return values;
}

describe("theme_css", () => {
    it("theme_css_dark_applies_with_and_without_the_attribute", () => {
        const chosen = resolvedVariables("dark");
        const unstyled = resolvedVariables(null);
        // Dark is the default (§3), so an attribute-less root is already the dark ground.
        expect(chosen["--ah-ground"]).toBe(THEMES.dark.ground);
        expect(unstyled["--ah-ground"]).toBe(THEMES.dark.ground);
        expect(chosen["--ah-text"]).toBe(THEMES.dark.text);
        expect(unstyled["--ah-text"]).toBe(THEMES.dark.text);
    });

    for (const name of ["dark", "light"] as const) {
        it(`theme_css_${name}_matches_tokens`, () => {
            // Radii, the font stacks and the focus ring are theme-independent, so they sit on
            // `:root` and are in the same resolved set.
            const expected = { ...cssScaleVariables(), ...cssVariables(THEMES[name]) };
            const applied = resolvedVariables(name);
            expect(Object.keys(applied).sort()).toEqual(Object.keys(expected).sort());
            expect(applied).toEqual(expected);
        });
    }

    it("theme_css_theme_blocks_are_top_level", () => {
        // The shape that broke the window: a block whose declarations never reach `:root`.
        expect(nestedDeclarations(css)).toEqual([]);
        expect(themeSelectorsBelowTopLevel(css)).toEqual([]);
        for (const name of ["dark", "light"] as const) {
            for (const [property, value] of Object.entries(resolvedVariables(name))) {
                expect(value, `${property} is empty under ${name}`).not.toBe("");
            }
        }
    });

    it("theme_css_nested_theme_block_is_not_applied", () => {
        const nested = `:root {\n    :root[data-theme="dark"] {\n        --ah-ground: #141517;\n    }\n}\n`;
        expect(nestedDeclarations(nested)).toEqual(["--ah-ground"]);
        expect(themeSelectorsBelowTopLevel(nested)).toEqual([':root[data-theme="dark"]']);
        // An empty nested block carries no declaration for the depth sweep to see, so the selector
        // check is what catches it.
        expect(themeSelectorsBelowTopLevel(`:root {\n    :root[data-theme="light"] {\n    }\n}\n`)).toEqual([
            ':root[data-theme="light"]',
        ]);
        // And the window gets nothing back, which is what NEW-1's white page was.
        expect(resolvedVariables("dark", nested)["--ah-ground"]).toBe("");
    });

    it("theme_css_ships_the_fonts_locally", () => {
        expect(css).not.toContain("fonts.googleapis");
        expect(css).not.toContain("fonts.gstatic");
        for (const file of ["Manrope-Variable", "Inter-Variable", "JetBrainsMono-Variable"]) {
            const path = join(root, "src/assets/fonts", `${file}.woff2`);
            expect(existsSync(path), `${file}.woff2 is missing`).toBe(true);
        }
        for (const file of ["Manrope-OFL", "Inter-OFL", "JetBrainsMono-OFL"]) {
            const path = join(root, "src/assets/fonts", `${file}.txt`);
            expect(existsSync(path), `${file}.txt is missing`).toBe(true);
        }
    });
});
