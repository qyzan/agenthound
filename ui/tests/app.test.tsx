// T-144: the window's root. §8 "daemon not running → full-window notice with Start monitoring",
// §2 screen routing, and `agenthound://` links picking a screen. The screens below the nav answer
// their own degraded case, so this gate only asserts that they are mounted and named.

import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../src/app/App";
import { NAV, screenForLink } from "../src/app/screens";
import type { DaemonState } from "../src/ipc_client";

afterEach(cleanup);

const text = () => document.body.textContent ?? "";

const LIVE: DaemonState = {
    state: "live",
    verdict: "Watching, nothing suspicious",
    posture: "ok 0",
    sensors: ["net", "file", "process"],
    gaps: [],
};

const UNSCANNED: DaemonState = {
    state: "live",
    verdict: "Coverage incomplete",
    posture: "unknown",
    sensors: ["net"],
    gaps: ["dns-name-visibility"],
};

const DEGRADED: DaemonState = {
    state: "degraded",
    reason: "daemon unreachable: /run/agenthound/daemon.sock: No such file or directory",
};

function noDeepLinks() {
    return () => {};
}

describe("app", () => {
    it("app_degraded_status_renders_the_notice_and_starts_monitoring", async () => {
        const startMonitoring = vi.fn(async () => LIVE);
        render(
            <App
                loadStatus={async () => DEGRADED}
                startMonitoring={startMonitoring}
                subscribeDeepLink={noDeepLinks}
            />,
        );

        await waitFor(() => expect(text()).toContain("agenthound is not monitoring yet"));
        expect(text()).toContain("daemon unreachable");
        // Nothing is rendered as data while the daemon is missing.
        expect(text()).not.toContain("Watching, nothing suspicious");

        fireEvent.click(screen.getByRole("button", { name: "Start monitoring" }));
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        expect(startMonitoring).toHaveBeenCalledTimes(1);
        expect(text()).toContain("ok 0");
        expect(text()).toContain("process");
    });

    it("app_start_that_produces_no_socket_stays_degraded_with_its_reason", async () => {
        render(
            <App
                loadStatus={async () => DEGRADED}
                startMonitoring={async () => ({
                    state: "degraded",
                    reason: "could not start agenthoundd: No such file or directory (os error 2)",
                })}
                subscribeDeepLink={noDeepLinks}
            />,
        );

        await waitFor(() => expect(text()).toContain("agenthound is not monitoring yet"));
        fireEvent.click(screen.getByRole("button", { name: "Start monitoring" }));
        await waitFor(() => expect(text()).toContain("could not start agenthoundd"));
        expect(text()).not.toContain("Watching, nothing suspicious");
    });

    it("app_routes_every_screen_and_returns_to_the_overview", async () => {
        render(<App loadStatus={async () => LIVE} subscribeDeepLink={noDeepLinks} />);

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        expect(NAV.map(item => item.label)).toEqual([
            "Overview",
            "Agents",
            "Timeline",
            "Doctor",
            "Settings",
        ]);

        for (const [label, marker] of [
            ["Agents", "Agent inventory unavailable"],
            ["Timeline", "Timeline unavailable"],
            ["Doctor", "Doctor unavailable"],
            ["Settings", "Settings unavailable"],
        ] as const) {
            fireEvent.click(screen.getByRole("button", { name: label }));
            await waitFor(() => expect(text()).toContain(marker));
            expect(screen.getByRole("button", { name: label }).getAttribute("aria-current")).toBe(
                "page",
            );
        }

        fireEvent.click(screen.getByRole("button", { name: "Overview" }));
        expect(text()).toContain("Watching, nothing suspicious");
    });

    it("app_unknown_deep_link_leaves_the_screen_alone", async () => {
        let push: (url: string) => void = () => {};
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={handler => {
                    push = handler;
                    return () => {};
                }}
            />,
        );

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        act(() => push("agenthound://settings"));
        await waitFor(() => expect(text()).toContain("Settings unavailable"));

        act(() => push("agenthound://not-a-screen"));
        expect(text()).toContain("Settings unavailable");
        expect(screen.getByRole("button", { name: "Settings" }).getAttribute("aria-current")).toBe(
            "page",
        );
        expect(screenForLink({ kind: "timeline" })).toBe("timeline");
        expect(screenForLink({ kind: "incident", id: "inc_9f2a" })).toBe("timeline");
    });

    it("app_never_scanned_offers_the_first_run_setup_instead_of_a_clean_verdict", async () => {
        render(<App loadStatus={async () => UNSCANNED} subscribeDeepLink={noDeepLinks} />);

        await waitFor(() => expect(text()).toContain("Coverage incomplete"));
        expect(text()).toContain("This machine has never been scanned");
        expect(text()).toContain("Coverage is unknown, not clean");

        fireEvent.click(screen.getByRole("button", { name: "Run first-run setup" }));
        expect(text()).toContain("First-run wizard");
    });
});
