// T-239: the window has one string catalogue. Every visible string is `t(key)` reading
// `src/i18n/en.ts`, so a second language is one file beside it (T-240) and no screen changes.
// Positive: a rendered screen shows the catalogue's text. Negative: a literal typed where a
// `.tsx` renders fails this walk — the catalogue cannot silently fall behind the screens.

import React from "react";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen } from "@testing-library/react";
import ts from "typescript";
import { afterEach, describe, expect, it } from "vitest";

import { ShortcutSheet } from "../src/a11y/ShortcutSheet";
import { SHORTCUTS } from "../src/a11y/shortcuts";
import { en, t } from "../src/i18n/en";

afterEach(cleanup);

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
