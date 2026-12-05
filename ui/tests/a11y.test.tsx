// T-056: the accessibility pass `docs/desktop.md` §6 promises — a keyboard path from the tray to an
// action with a `?` sheet, an accessible name on every control, each timeline row announced with its
// summary, and text that scales with the page (200 % zoom / 320 px) because no size is fixed in px.

import React from "react";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { HelpShortcut, ShortcutSheet } from "../src/a11y/ShortcutSheet";
import { isHelpKey, KEYBOARD_PATH, SHORTCUTS } from "../src/a11y/shortcuts";
import { SeverityTag } from "../src/components/primitives";
import { Doctor } from "../src/doctor/Doctor";
import type { DoctorReport } from "../src/doctor/capabilities";
import { Timeline } from "../src/incident/Timeline";
import type { IncidentBackend } from "../src/incident/backend";
import type { Episode } from "../src/incident/types";
import { applyTheme } from "../src/theme/apply";
import type { ThemeName } from "../src/theme/tokens";
import { Tray } from "../src/tray/Tray";

afterEach(cleanup);

const REPORT: DoctorReport = {
    capabilities: [{ id: "process-tree", fidelity: "full" }],
    degraded: [],
};

const EPISODE: Episode = {
    id: "ep_1",
    at: "09:41",
    agent: "claude",
    read: { class: "config", label: "~/.claude/settings.json", digest: "9f2a" },
    destination: { domain: "api.anthropic.com", bytes_out: 4200 },
    tier: "high",
    score: 72,
    join: { read: "ev_r", socket: "ev_s", destination: "ev_d" },
    incident_id: "inc_1",
};

function fakeIncident(entries: { kind: "episode"; episode: Episode }[]): IncidentBackend {
    return {
        timelineQuery: vi.fn(async () => entries),
        incidentGet: vi.fn(),
        ack: vi.fn(),
        snooze: vi.fn(),
        exportBundle: vi.fn(),
    } as unknown as IncidentBackend;
}

// T-173: §6 has to hold in both themes, so the themed assertions run once per theme. `AH_THEME`
// narrows the run to one of them (`npm --prefix ui test -- a11y` twice, once per value).
const THEMES: ThemeName[] =
    process.env.AH_THEME === "light"
        ? ["light"]
        : process.env.AH_THEME === "dark"
          ? ["dark"]
          : ["dark", "light"];

const CONTROL_ROLES = ["button", "link", "textbox", "combobox", "checkbox", "radio", "tab"] as const;

function assertNamed(container: HTMLElement, where: string) {
    for (const role of CONTROL_ROLES) {
        for (const node of Array.from(container.querySelectorAll<HTMLElement>(`[role="${role}"]`))) {
            expect(node.getAttribute("aria-label") ?? node.textContent?.trim(), `${where}: ${role}`).toBeTruthy();
        }
        const implicit: Record<string, string> = {
            button: "button",
            link: "a[href]",
            textbox: "input:not([type=checkbox]):not([type=radio]), textarea",
            combobox: "select",
            checkbox: "input[type=checkbox]",
            radio: "input[type=radio]",
        };
        const selector = implicit[role];
        if (!selector) continue;
        for (const node of Array.from(container.querySelectorAll<HTMLElement>(selector))) {
            const labelled =
                node.getAttribute("aria-label") ??
                node.getAttribute("title") ??
                (node.id ? container.querySelector(`label[for="${node.id}"]`)?.textContent : undefined) ??
                node.closest("label")?.textContent ??
                node.textContent;
            expect(labelled?.trim(), `${where}: ${role} ${selector}`).toBeTruthy();
        }
    }
}

function sourceFiles(dir: string): string[] {
    return readdirSync(dir).flatMap(name => {
        const path = join(dir, name);
        if (statSync(path).isDirectory()) return sourceFiles(path);
        return /\.tsx?$/.test(name) ? [path] : [];
    });
}

describe("a11y", () => {
    it("a11y_help_shortcut_opens_the_sheet_and_escape_closes_it", () => {
        render(<HelpShortcut />);
        expect(screen.queryByRole("dialog")).toBeNull();

        fireEvent.keyDown(document.body, { key: "?" });

        const dialog = screen.getByRole("dialog", { name: "Keyboard shortcuts" });
        expect(dialog.getAttribute("aria-modal")).toBe("true");
        // The close button takes focus, so a keyboard user is inside the dialog, not behind it.
        expect(document.activeElement?.textContent).toBe("Close");

        fireEvent.keyDown(window, { key: "Escape" });
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("a11y_question_mark_inside_a_field_is_text_not_the_shortcut", () => {
        expect(isHelpKey({ key: "?" })).toBe(true);
        expect(isHelpKey({ key: "?", target: { tagName: "INPUT" } })).toBe(false);
        expect(isHelpKey({ key: "?", target: { tagName: "TEXTAREA" } })).toBe(false);
        expect(isHelpKey({ key: "?", ctrlKey: true })).toBe(false);
        expect(isHelpKey({ key: "x" })).toBe(false);

        render(<HelpShortcut />);
        const input = document.createElement("input");
        document.body.appendChild(input);
        fireEvent.keyDown(input, { key: "?" });
        expect(screen.queryByRole("dialog")).toBeNull();
    });

    it("a11y_shortcut_sheet_documents_the_tray_to_action_path_in_order", () => {
        render(<ShortcutSheet onClose={() => {}} />);
        const path = screen.getByRole("dialog").querySelectorAll("ol li");
        expect(Array.from(path).map(node => node.textContent)).toEqual(KEYBOARD_PATH);

        // §6: tray → open → list → incident → action.
        expect(KEYBOARD_PATH[0]).toContain("Tray");
        expect(KEYBOARD_PATH[1]).toContain("Timeline");
        expect(KEYBOARD_PATH[2]).toContain("incident");
        expect(KEYBOARD_PATH[3]).toContain("remediation");

        // Every documented key is on the sheet, `?` first.
        expect(SHORTCUTS[0].keys).toBe("?");
        for (const shortcut of SHORTCUTS) {
            expect(screen.getByText(shortcut.keys)).toBeTruthy();
            expect(screen.getByText(shortcut.action)).toBeTruthy();
        }
    });

    it("a11y_every_control_on_the_doctor_tray_and_incident_has_a_name", async () => {
        const doctor = render(<Doctor backend={{ report: vi.fn(async () => REPORT) }} />);
        await waitFor(() =>
            expect(doctor.container.querySelectorAll("[data-capability]").length).toBeGreaterThan(0),
        );
        assertNamed(doctor.container, "doctor");
        doctor.unmount();

        const tray = render(
            <Tray
                facts={{ degradedSensors: 0, failingSinks: 0, openCritical: 0, pausedUntil: null, now: 0 }}
                incidents={[]}
                trayEnabled
                onOpen={() => {}}
                onSnooze={() => {}}
                onPause={() => {}}
                onResume={() => {}}
                onCutCord={() => {}}
                onQuit={() => {}}
            />,
        );
        assertNamed(tray.container, "tray");
        tray.unmount();

        const timeline = render(<Timeline backend={fakeIncident([{ kind: "episode", episode: EPISODE }])} />);
        await waitFor(() => expect(timeline.container.querySelector("li")).not.toBeNull());
        assertNamed(timeline.container, "timeline");
    });

    it("a11y_timeline_row_announces_its_summary", async () => {
        const { container } = render(<Timeline backend={fakeIncident([{ kind: "episode", episode: EPISODE }])} />);
        await waitFor(() => expect(container.querySelector("li")).not.toBeNull());

        const row = container.querySelector("li button");
        const label = row?.getAttribute("aria-label") ?? "";
        // Text, not colour alone: time, agent, what was read, where it went, tier and score.
        for (const part of ["09:41", "claude", "config", "4200", "api.anthropic.com", "high", "72"]) {
            expect(label, `row summary missing ${part}`).toContain(part);
        }
        expect(row?.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(row as HTMLElement);
        expect(row?.getAttribute("aria-expanded")).toBe("true");
    });

    it("a11y_each_theme_keeps_controls_named_and_the_focus_ring_visible", async () => {
        const css = readFileSync("src/theme/theme.css", "utf8");
        // Both palettes have to define the ring's colour, or one theme paints it in nothing.
        for (const block of css.matchAll(/:root\[data-theme="(dark|light)"\]\s*\{([^}]*)\}/g)) {
            expect(block[2], `${block[1]} has no --ah-focus`).toContain("--ah-focus:");
        }
        // §6: the ring is drawn from tokens and offset, not a browser default that overhangs.
        expect(css).toMatch(/:focus-visible\s*\{[^}]*outline:\s*var\(--ah-focus-width\)\s+solid\s+var\(--ah-focus\)/);

        for (const theme of THEMES) {
            applyTheme(theme);
            expect(document.documentElement.dataset.theme).toBe(theme);

            const doctor = render(<Doctor backend={{ report: vi.fn(async () => REPORT) }} />);
            await waitFor(() =>
                expect(doctor.container.querySelectorAll("[data-capability]").length).toBeGreaterThan(0),
            );
            assertNamed(doctor.container, `doctor/${theme}`);
            // The state is a word inside the pill; the pill's colour repeats it.
            for (const state of Array.from(doctor.container.querySelectorAll("[data-state]"))) {
                expect(state.textContent?.trim(), `doctor/${theme}: empty state`).toBeTruthy();
            }
            doctor.unmount();

            const timeline = render(
                <Timeline backend={fakeIncident([{ kind: "episode", episode: EPISODE }])} />,
            );
            await waitFor(() => expect(timeline.container.querySelector("li")).not.toBeNull());
            assertNamed(timeline.container, `timeline/${theme}`);
            timeline.unmount();
        }
        delete document.documentElement.dataset.theme;
    });

    it("a11y_severity_is_a_word_and_a_shape_in_both_themes", () => {
        const shapes = new Set<string>();
        for (const theme of THEMES) {
            applyTheme(theme);
            for (const [tone, label] of [
                ["critical", "Critical"],
                ["high", "High"],
                ["warn", "Warn"],
                ["ok", "Resolved"],
            ] as const) {
                const { container, unmount } = render(<SeverityTag tone={tone} label={label} />);
                // The word, then the icon: the colour is never the only signal.
                expect(container.textContent).toContain(label);
                const path = container.querySelector("svg path");
                expect(path, `${tone}/${theme} has no icon`).not.toBeNull();
                shapes.add(path?.getAttribute("d") ?? "");
                unmount();
            }
        }
        // Four tones, four shapes: two severities never share an outline.
        expect(shapes.size).toBe(4);
        delete document.documentElement.dataset.theme;
    });

    it("a11y_no_fixed_px_sizes_in_the_stylesheets", () => {
        // The .tsx guard above covers inline styles; the Calm sheets have to be relative too, or
        // 200 % zoom clips and a 320 px window loses its controls.
        const offenders: string[] = [];
        for (const file of sourceFiles("src").flatMap(path =>
            /\.[tj]sx?$/.test(path) ? [] : [path],
        )) {
            if (!/\.css$/.test(file)) continue;
            const text = readFileSync(file, "utf8");
            for (const match of text.matchAll(/(font-size|width|height):\s*[0-9.]+px/g)) {
                offenders.push(`${file}: ${match[0]}`);
            }
        }
        expect(offenders).toEqual([]);
    });

    it("a11y_text_is_relative_so_200_percent_zoom_scales_it", () => {
        // jsdom has no layout, so the guard is on the source: a px font size or a fixed px
        // width/height stops scaling at 200 % and clips at 320 px wide.
        const offenders: string[] = [];
        for (const file of sourceFiles("src")) {
            const text = readFileSync(file, "utf8");
            for (const match of text.matchAll(/(fontSize|width|height):\s*"[0-9.]+px"/g)) {
                offenders.push(`${file}: ${match[0]}`);
            }
        }
        expect(offenders).toEqual([]);
    });
});
