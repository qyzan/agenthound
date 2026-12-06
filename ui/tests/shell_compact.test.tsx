// T-285: the window has no native title bar. A left sidebar carries the screens, a slim strip is
// the drag region with the three window buttons, and only the content area scrolls.

import { readFileSync } from "node:fs";
import { join } from "node:path";

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "../src/app/App";

afterEach(cleanup);

const LIVE = {
    state: "live" as const,
    verdict: "Watching, nothing suspicious",
    posture: "ok 0",
    sensors: ["net"],
    gaps: [],
};

const sheet = readFileSync(join(process.cwd(), "src/app/shell.css"), "utf8");

describe("compact shell", () => {
    it("shell_strip_is_the_drag_region_with_three_window_buttons", async () => {
        const view = render(<App loadStatus={async () => LIVE} subscribeDeepLink={() => () => {}} />);
        await waitFor(() => expect(screen.getByRole("button", { name: "Home" })).toBeTruthy());
        const header = view.container.querySelector("header.ah-header")!;
        expect(header.hasAttribute("data-tauri-drag-region")).toBe(true);
        const group = screen.getByRole("group", { name: "Window" });
        const names = [...group.querySelectorAll("button")].map(b => b.getAttribute("aria-label"));
        expect(names).toEqual(["Minimise", "Maximise", "Close window"]);
        // No Tauri in the test build: pressing them must not throw.
        group.querySelectorAll("button").forEach(b => b.click());
    });

    it("shell_sidebar_lists_the_screens_with_settings_pinned_last", async () => {
        const view = render(<App loadStatus={async () => LIVE} subscribeDeepLink={() => () => {}} />);
        await waitFor(() => expect(screen.getByRole("button", { name: "Home" })).toBeTruthy());
        const items = [...view.container.querySelectorAll(".ah-sidebar .ah-side-item")];
        expect(items.map(i => i.textContent)).toEqual(["Home", "Activity", "Agents", "Health", "Settings"]);
        expect(items[4].getAttribute("data-pinned")).toBe("true");
        expect(view.container.querySelector(".ah-sidebar")?.closest("header")).toBeNull();
    });

    it("shell_content_area_is_the_scroller_and_the_chrome_is_not", async () => {
        const view = render(<App loadStatus={async () => LIVE} subscribeDeepLink={() => () => {}} />);
        await waitFor(() => expect(screen.getByTestId("scroll-area")).toBeTruthy());
        const scroll = screen.getByTestId("scroll-area");
        expect(scroll.querySelector("main")).not.toBeNull();
        expect(scroll.closest("header")).toBeNull();
        expect(view.container.querySelector(".ah-window-shell")?.contains(scroll)).toBe(true);
        expect(sheet).toMatch(/\.ah-scroll\s*\{[^}]*overflow-y:\s*auto/);
        expect(sheet).toMatch(/\.ah-window-shell\s*\{[^}]*overflow:\s*hidden/);
        expect(sheet).toMatch(/max-width:\s*56rem/);
    });

    it("shell_window_is_undecorated_and_permitted_to_drag_and_resize", () => {
        const conf = JSON.parse(readFileSync(join(process.cwd(), "tauri.conf.json"), "utf8"));
        expect(conf.app.windows[0].decorations).toBe(false);
        const cap = JSON.parse(readFileSync(join(process.cwd(), "capabilities/default.json"), "utf8"));
        for (const p of [
            "core:window:allow-start-dragging",
            "core:window:allow-start-resize-dragging",
            "core:window:allow-minimize",
            "core:window:allow-toggle-maximize",
            "core:window:allow-close",
            "core:window:allow-is-maximized",
        ]) {
            expect(cap.permissions).toContain(p);
        }
    });
});
