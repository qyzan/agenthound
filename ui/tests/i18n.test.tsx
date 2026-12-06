// T-239: the window has one string catalogue. Every visible string is `t(key)` reading
// `src/i18n/en.ts`, so a second language is one file beside it (T-240) and no screen changes.
// Positive: a rendered screen shows the catalogue's text. Negative: a literal typed where a
// `.tsx` renders fails this walk — the catalogue cannot silently fall behind the screens.

import React from "react";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import ts from "typescript";
import { afterEach, describe, expect, it } from "vitest";

import { ShortcutSheet } from "../src/a11y/ShortcutSheet";
import { SHORTCUTS } from "../src/a11y/shortcuts";
import { App } from "../src/app/App";
import { en, missingKeys, setLocale, t, translate, type Locale } from "../src/i18n/en";
import type { DaemonState } from "../src/ipc_client";
import type { SettingsBackend, SettingsSnapshot } from "../src/settings/backend";

afterEach(() => {
    cleanup();
    setLocale("en");
});

const text = () => document.body.textContent ?? "";

/** A live daemon with a coverage gap: Overview's tag is the "needs attention" one. */
const GAPPED: DaemonState = {
    state: "live",
    verdict: "Coverage incomplete",
    posture: "unknown",
    sensors: ["net"],
    gaps: ["dns-name-visibility"],
};

const SETTINGS: SettingsSnapshot = {
    values: {
        "app.locale": "en",
        "app.theme": "system",
        "app.tray": true,
        "app.config_path": null,
        "app.log_level": "info",
    },
    sources: {},
};

function settingsBackend(): SettingsBackend {
    return {
        load: async () => SETTINGS,
        set: async () => {},
        reset: async () => {},
        testSink: async () => ({ ok: true }),
        openConfig: async () => {},
        snoozes: async () => [],
    };
}

/** Every `.tsx` under `dir`. */
function sources(dir: string): string[] {
    const out: string[] = [];
    for (const name of readdirSync(dir)) {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) out.push(...sources(path));
        else if (path.endsWith(".tsx")) out.push(path);
    }
    return out;
}

/** The attributes whose value a person reads or a screen reader announces. */
const NAMED = new Set(["aria-label", "title", "placeholder", "alt"]);

/** The string literals a `.tsx` puts on screen: JSX text, a named attribute, or a literal in a
 * rendering position inside a child expression (a bare literal, or a branch of `?:`, `&&`, `||`).
 * A `t("key")` argument is the catalogue's key, not a rendered string, so it is not one. */
function literalsIn(file: string): string[] {
    const source = readFileSync(file, "utf8");
    const tree = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const found: string[] = [];
    const where = (node: ts.Node) => {
        const { line } = tree.getLineAndCharacterOfPosition(node.getStart(tree));
        return `${file}:${line + 1}: ${node.getText(tree)}`;
    };
    const isCatalogueKey = (node: ts.Node): boolean => {
        const parent = node.parent;
        return (
            parent !== undefined &&
            ts.isCallExpression(parent) &&
            parent.arguments[0] === node &&
            ts.isIdentifier(parent.expression) &&
            parent.expression.text === "t"
        );
    };
    const rendered = (node: ts.Node): void => {
        if (
            (ts.isStringLiteral(node) ||
                ts.isNoSubstitutionTemplateLiteral(node) ||
                ts.isTemplateExpression(node)) &&
            /[A-Za-z]/.test(node.getText(tree)) &&
            !isCatalogueKey(node)
        ) {
            found.push(where(node));
        }
        if (ts.isParenthesizedExpression(node)) rendered(node.expression);
        if (ts.isConditionalExpression(node)) {
            rendered(node.whenTrue);
            rendered(node.whenFalse);
        }
        if (ts.isBinaryExpression(node)) {
            const operator = node.operatorToken.getText(tree);
            if (operator === "&&") rendered(node.right);
            if (operator === "||" || operator === "??") {
                rendered(node.left);
                rendered(node.right);
            }
        }
    };
    const visitAttributes = (attributes: ts.JsxAttributes) => {
        for (const property of attributes.properties) {
            if (!ts.isJsxAttribute(property)) continue;
            const name = property.name.getText(tree);
            const initializer = property.initializer;
            if (!initializer) continue;
            if (NAMED.has(name) && ts.isStringLiteral(initializer)) found.push(where(initializer));
            if (ts.isJsxExpression(initializer) && initializer.expression) {
                // An attribute's expression is not rendered as text, but a nested element is.
                const nested = (node: ts.Node) => {
                    if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
                        visitElement(node);
                        return;
                    }
                    ts.forEachChild(node, nested);
                };
                nested(initializer.expression);
            }
        }
    };
    const visitChild = (child: ts.JsxChild) => {
        if (ts.isJsxText(child)) {
            if (/[A-Za-z]/.test(child.getText(tree))) found.push(where(child));
        } else if (ts.isJsxExpression(child) && child.expression) {
            rendered(child.expression);
            const nested = (node: ts.Node) => {
                if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
                    visitElement(node);
                    return;
                }
                ts.forEachChild(node, nested);
            };
            nested(child.expression);
        } else if (ts.isJsxElement(child) || ts.isJsxSelfClosingElement(child)) {
            visitElement(child);
        }
    };
    const visitElement = (element: ts.JsxElement | ts.JsxSelfClosingElement) => {
        if (ts.isJsxElement(element)) {
            visitAttributes(element.openingElement.attributes);
            element.children.forEach(visitChild);
        } else {
            visitAttributes(element.attributes);
        }
    };
    const walk = (node: ts.Node) => {
        if (ts.isJsxElement(node) || ts.isJsxSelfClosingElement(node)) {
            visitElement(node);
            return;
        }
        ts.forEachChild(node, walk);
    };
    walk(tree);
    return found;
}

describe("i18n", () => {
    it("i18n_no_tsx_renders_a_literal_outside_the_catalogue", () => {
        const offenders = sources("src").flatMap(literalsIn);
        expect(offenders).toEqual([]);
    });

    it("i18n_every_en_key_has_an_indonesian_translation", () => {
        expect(missingKeys("id")).toEqual([]);
        expect(Object.keys(en).length).toBeGreaterThan(400);
    });

    it("i18n_a_missing_translation_falls_back_to_english", () => {
        // A catalogue that lags behind `en.ts` must never draw a blank or a key: English shows.
        expect(translate("fr" as Locale, "overview.needs_attention")).toBe("Needs attention");
    });

    it("i18n_app_locale_id_renders_perlu_perhatian_for_the_verdict", async () => {
        render(
            <App
                loadStatus={async () => GAPPED}
                loadLocale={async () => "id"}
                subscribeDeepLink={() => () => {}}
            />,
        );

        await waitFor(() => expect(text()).toContain("Perlu perhatian"));
        expect(text()).not.toContain("Needs attention");
        expect(screen.getByRole("button", { name: "Agen" })).toBeTruthy();
    });

    it("i18n_changing_the_language_setting_switches_the_window_live", async () => {
        render(
            <App
                loadStatus={async () => GAPPED}
                loadLocale={async () => "en"}
                subscribeDeepLink={() => () => {}}
                settings={settingsBackend()}
            />,
        );

        fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
        const select = (await screen.findByLabelText("Language")) as HTMLSelectElement;
        expect(select.value).toBe("en");

        fireEvent.change(select, { target: { value: "id" } });

        // The same window, still mounted: the heading and every label are Indonesian at once.
        await waitFor(() => expect(text()).toContain("Pengaturan"));
        expect(document.querySelector(".ah-window")?.getAttribute("data-locale")).toBe("id");
        expect(screen.getByRole("button", { name: "Agen" })).toBeTruthy();
        expect(text()).not.toContain("Needs attention");
        // The settings tables are rebuilt on the switch: their labels are not frozen at import.
        expect(text()).toContain("Mulai saat login");
        expect(text()).toContain("Pantau direktori home");
        expect(text()).not.toContain("Start at login");
        expect(text()).not.toContain("Watch home directory");
        expect(text()).not.toContain("High-fidelity sensors");
    });

    it("i18n_id_shortcut_sheet_reads_the_catalogue", () => {
        setLocale("id");
        render(<ShortcutSheet onClose={() => {}} />);
        expect(screen.getByRole("dialog").getAttribute("aria-label")).toBe(
            t("shortcutsheet.keyboard_shortcuts"),
        );
        expect(text()).toContain("Papan ketik");
        expect(text()).toContain("Buka lembar pintasan ini");
        expect(text()).toContain("Tray → Buka (atau Ctrl+Shift+A)");
        expect(text()).not.toContain("Open this shortcut sheet");
    });

    it("i18n_a_rendered_screen_reads_its_text_from_the_catalogue", () => {
        render(<ShortcutSheet onClose={() => {}} />);
        expect(screen.getByRole("dialog").getAttribute("aria-label")).toBe(
            t("shortcutsheet.keyboard_shortcuts"),
        );
        for (const shortcut of SHORTCUTS) {
            expect(screen.getByText(shortcut.action)).toBeTruthy();
        }
        expect(en["shortcutsheet.keyboard_shortcuts"]).toBe("Keyboard shortcuts");
    });
});
