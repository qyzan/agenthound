import { describe, expect, it } from "vitest";

import { contrastRatio } from "../src/theme/contrast";
import { THEMES, contrastPairs, type Theme } from "../src/theme/tokens";

// T-166: the palette is only as good as its worst pairing, so every declared text pair is measured
// in WCAG terms rather than trusted from the artboards.
/** The pairs in `theme` that miss §1.4.3, named; empty means the palette holds. */
function unreadable(label: string, theme: Theme): string[] {
    const failures: string[] = [];
    for (const pair of contrastPairs(theme)) {
        const ratio = contrastRatio(pair.fg, pair.bg);
        const floor = pair.large ? 3 : 4.5;
        if (ratio < floor) {
            failures.push(
                `${label} ${pair.label}: ${pair.fg} on ${pair.bg} = ${ratio.toFixed(2)}:1 (needs ${floor})`,
            );
        }
    }
    return failures;
}

describe("theme_contrast", () => {
    for (const name of ["dark", "light"] as const) {
        it(`theme_contrast_${name}_pairs_are_readable`, () => {
            expect(unreadable(name, THEMES[name])).toEqual([]);
        });
    }

    it("theme_contrast_rejects_a_planted_low_pair", () => {
        // §1.4.3: #5D636E on the dark ground is well under 4.5:1, so a palette carrying it must be
        // named as failing — the check itself is what the palettes above are held to.
        expect(contrastRatio("#5D636E", "#141517")).toBeLessThan(4.5);
        const planted: Theme = { ...THEMES.dark, textSecondary: "#5D636E" };
        expect(unreadable("planted", planted)).toContain(
            "planted secondary on ground: #5D636E on #141517 = " +
                `${contrastRatio("#5D636E", "#141517").toFixed(2)}:1 (needs 4.5)`,
        );
    });
});
