import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import { describe, expect, it } from "vitest";

import { THEMES, cssScaleVariables, cssVariables } from "../src/theme/tokens";

// T-167: the stylesheet is what the window actually wears, so it must declare exactly what the
// tokens say — and the bundled fonts, not a remote origin (§1 forbids one).

// Vitest runs from `ui/`, so the paths are the project's.
const root = process.cwd();
const css = readFileSync(join(root, "src/theme/theme.css"), "utf8");

/** The `--ah-*` declarations of the block that starts at `selector`. */
function declarations(selector: string): Record<string, string> {
    const start = css.indexOf(selector);
    expect(start, `theme.css has no ${selector}`).toBeGreaterThanOrEqual(0);
    const body = css.slice(css.indexOf("{", start) + 1, css.indexOf("}", start));
    const found: Record<string, string> = {};
    for (const match of body.matchAll(/(--ah-[a-z-]+):\s*([^;]+);/g)) {
        found[match[1]] = match[2].trim();
    }
    return found;
}

describe("theme_css", () => {
    for (const name of ["dark", "light"] as const) {
        it(`theme_css_${name}_matches_tokens`, () => {
            expect(declarations(`:root[data-theme="${name}"]`)).toEqual(cssVariables(THEMES[name]));
        });
    }

    it("theme_css_scales_match_tokens", () => {
        // Radii, the font stacks and the focus ring are theme-independent, so they sit on `:root`.
        expect(declarations(":root {")).toEqual(cssScaleVariables());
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
