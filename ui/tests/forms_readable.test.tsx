// T-283: the controls are readable in both themes and the window uses its width. jsdom loads no
// stylesheet, so the tests check what the markup carries (the themed classes) and what the sheets
// say about those classes (token colours, no hex, no fixed column).

import { readFileSync } from "node:fs";
import { join } from "node:path";

import { cleanup, render, waitFor } from "@testing-library/react";
import React from "react";
import { afterEach, describe, expect, it } from "vitest";

import { Settings } from "../src/settings/Settings";
import { CONTROLS } from "../src/settings/schema";
import type { SettingsBackend, SettingsSnapshot } from "../src/settings/backend";
import { contrastRatio } from "../src/theme/contrast";
import { THEMES } from "../src/theme/tokens";

afterEach(cleanup);

const root = process.cwd();
const sheet = (path: string) => readFileSync(join(root, "src", path), "utf8");

const SNAPSHOT: SettingsSnapshot = {
    values: { "app.locale": "en", "app.theme": "dark", "app.autostart": false, "app.config_path": null },
    sources: {},
};

const backend: SettingsBackend = {
    load: async () => SNAPSHOT,
    set: async () => {},
    reset: async () => {},
    testSink: async () => ({ ok: true }),
    openConfig: async () => {},
    snoozes: async () => [],
};

/** The declarations of the first rule whose selector list names `selector`. */
function rule(css: string, selector: string): string {
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const match = new RegExp(`(?:^|[\\n,]\\s*)${escaped}\\s*(?:,[^{}]*)?\\{([^}]*)\\}`).exec(css);
    return match?.[1] ?? "";
}

describe("forms_readable", () => {
    it("forms_every_select_and_input_in_settings_carries_the_themed_class", async () => {
        const { container } = render(<Settings backend={backend} />);
        await waitFor(() => expect(container.querySelector('[data-key="app.autostart"]')).not.toBeNull());

        const selects = [...container.querySelectorAll("select")];
        expect(selects.length).toBeGreaterThan(5);
        for (const select of selects) {
            expect(select.className, select.getAttribute("aria-label") ?? "").toContain("ah-select");
        }
        for (const input of container.querySelectorAll('input:not([type="checkbox"])')) {
            expect(input.className, input.getAttribute("aria-label") ?? "").toContain("ah-input");
        }
        // T-287: booleans are switches (a named, checked-aware button), never a bare checkbox.
        expect(container.querySelectorAll('input[type="checkbox"]')).toHaveLength(0);
        const switches = container.querySelectorAll('button[role="switch"]');
        expect(switches.length).toBeGreaterThan(3);
        for (const toggle of switches) {
            expect(toggle.className).toContain("ah-switch");
            expect(toggle.getAttribute("aria-label")).toBeTruthy();
            expect(toggle.hasAttribute("aria-checked")).toBe(true);
        }
        // No bare button: every other button wears the primitives' styling, including the
        // disabled look.
        for (const button of container.querySelectorAll('button:not([role="switch"])')) {
            expect(button.className, button.textContent ?? "").toContain("ah-button");
        }
    });

    it("forms_the_sheets_read_colours_from_the_theme_tokens_only", () => {
        const forms = sheet("components/forms.css");
        const select = rule(forms, ".ah-select");
        expect(select).toContain("background-color: var(--ah-raised)");
        expect(select).toContain("color: var(--ah-text)");
        const options = rule(forms, ".ah-select option");
        expect(options).toContain("background-color: var(--ah-surface)");
        expect(options).toContain("color: var(--ah-text)");
        expect(rule(forms, ".ah-input::placeholder")).toContain("color: var(--ah-text-muted)");
        expect(rule(forms, ".ah-checkbox")).toContain("accent-color: var(--ah-link)");
        expect(rule(sheet("components/primitives.css"), ".ah-button:disabled")).toContain(
            "color: var(--ah-text-muted)",
        );
        for (const file of ["components/forms.css", "components/primitives.css", "settings/settings.css"]) {
            expect(sheet(file), `${file} holds a hex colour`).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
        }
        // The native popup follows the theme too.
        const theme = sheet("theme/theme.css");
        expect(theme).toContain("color-scheme: dark");
        expect(theme).toContain("color-scheme: light");
    });

    it("forms_muted_text_is_readable_on_every_control_background_in_both_themes", () => {
        for (const name of ["dark", "light"] as const) {
            const t = THEMES[name];
            for (const background of [t.ground, t.surface, t.raised]) {
                expect(contrastRatio(t.textMuted, background), `${name} muted on ${background}`).toBeGreaterThanOrEqual(4.5);
            }
        }
    });

    it("forms_placeholders_read_as_examples_not_as_values", () => {
        for (const control of CONTROLS) {
            if (!control.placeholder) continue;
            expect(control.placeholder, control.key).toMatch(/^e\.g\. /);
            expect(control.placeholder, control.key).not.toContain("/home/dev");
        }
    });

    it("forms_the_window_is_not_squeezed_into_a_narrow_column", () => {
        const shell = sheet("app/shell.css");
        expect(shell).not.toContain("72rem");
        expect(shell).toContain("clamp(1rem, 3vw, 2.5rem)");
        const main = rule(shell, ".ah-main");
        expect(main).toMatch(/max-width:\s*1[2-9]\d?rem/);
    });

    it("forms_settings_rows_cannot_push_a_control_past_the_card", () => {
        const css = sheet("settings/settings.css");
        expect(rule(css, ".ah-setting")).toContain("minmax(0, 1fr)");
        expect(rule(css, ".ah-setting-widget")).toContain("min-width: 0");
        expect(rule(sheet("components/forms.css"), ".ah-input")).toContain("width: 100%");
        expect(rule(sheet("components/forms.css"), ".ah-input")).toContain("box-sizing: border-box");
    });
});
