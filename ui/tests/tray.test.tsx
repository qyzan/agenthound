// T-054: the tray model and menu (`docs/desktop.md` §4), hide vs free-memory (§7), notifications and
// `agenthound://` deep links. The native icon is Tauri's; the behaviour lives here.

import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../src/app/App";
import type { IncidentBackend } from "../src/incident/backend";
import type { DaemonState } from "../src/ipc_client";
import { Tray } from "../src/tray/Tray";
import { parseDeepLink } from "../src/tray/deepLink";
import {
    BUDGET_MB,
    FREEZE_AFTER_MS,
    MEASURED_MB,
    initialLifecycle,
    reduceLifecycle,
    subscriptionActive,
    withinBudget,
} from "../src/tray/lifecycle";
import { badgeCount, isPaused, pauseUntil, trayTone, quitConfirmation } from "../src/tray/model";
import { dueNotifications } from "../src/tray/notify";

afterEach(cleanup);

const NOW = 1_700_000_000_000;

function facts(overrides: Partial<Parameters<typeof trayTone>[0]> = {}) {
    return {
        degradedSensors: 0,
        failingSinks: 0,
        openCritical: 0,
        pausedUntil: null,
        now: NOW,
        ...overrides,
    };
}

function renderTray(overrides: Partial<React.ComponentProps<typeof Tray>> = {}) {
    const props: React.ComponentProps<typeof Tray> = {
        facts: facts(),
        incidents: [],
        trayEnabled: true,
        onOpen: vi.fn(),
        onSnooze: vi.fn(),
        onPause: vi.fn(),
        onResume: vi.fn(),
        onCutCord: vi.fn(),
        onQuit: vi.fn(),
        ...overrides,
    };
    const view = render(<Tray {...props} />);
    return { ...props, unmount: view.unmount, container: view.container };
}

describe("tray", () => {
    it("tray_icon_is_red_for_an_open_critical_and_calm_when_clear", () => {
        const red = renderTray({ facts: facts({ openCritical: 1 }) });
        expect(red.container.querySelector('[data-tone="red"]')).not.toBeNull();
        red.unmount();

        const calm = renderTray();
        expect(calm.container.querySelector('[data-tone="calm"]')).not.toBeNull();
    });

    it("tray_icon_is_amber_for_a_degraded_sensor_failing_sink_or_pause", () => {
        expect(trayTone(facts({ degradedSensors: 1 }))).toBe("amber");
        expect(trayTone(facts({ failingSinks: 2 }))).toBe("amber");
        expect(trayTone(facts({ pausedUntil: pauseUntil(NOW, 60) }))).toBe("amber");
        expect(trayTone(facts({ openCritical: 1, degradedSensors: 1 }))).toBe("red");
    });

    it("tray_badge_counts_open_high_and_critical_and_clears_on_acknowledge", () => {
        const incidents = [
            { severity: "critical" as const, acknowledged: false },
            { severity: "high" as const, acknowledged: false },
            { severity: "low" as const, acknowledged: false },
            { severity: "high" as const, acknowledged: true },
        ];
        expect(badgeCount(incidents)).toBe(2);

        const open = renderTray({ incidents });
        expect(screen.getByLabelText("2 open incidents")).toBeTruthy();
        open.unmount();

        renderTray({ incidents: incidents.map(i => ({ ...i, acknowledged: true })) });
        expect(screen.queryByLabelText(/open incidents/)).toBeNull();
    });

    it("tray_pause_is_time_boxed_and_resumes_itself", () => {
        const until = pauseUntil(NOW, 15);
        expect(isPaused(until, NOW)).toBe(true);
        expect(isPaused(until, until)).toBe(false); // the end time is not paused
        expect(trayTone(facts({ pausedUntil: until, now: until + 1 }))).toBe("calm");

        renderTray({ facts: facts({ pausedUntil: until }) });
        expect(document.body.textContent).toContain("15 min left");
        expect(document.body.textContent).toContain("resumes itself");
    });

    it("tray_menu_offers_the_five_items_and_pauses_for_a_choice", () => {
        const props = renderTray();

        for (const label of ["Open", "Snooze 1 h", "Pause monitoring", "Cut the cord", "Quit"]) {
            expect(screen.getByRole("button", { name: label })).toBeTruthy();
        }
        fireEvent.click(screen.getByRole("button", { name: "Pause monitoring" }));
        for (const [label, minutes] of [["15 m", 15], ["1 h", 60], ["4 h", 240]] as const) {
            expect(screen.getByRole("button", { name: `pause ${minutes} minutes` }).textContent).toBe(label);
        }
        fireEvent.click(screen.getByRole("button", { name: "pause 60 minutes" }));
        expect(props.onPause).toHaveBeenCalledWith(60);

        fireEvent.click(screen.getByRole("button", { name: "Open" }));
        expect(props.onOpen).toHaveBeenCalled();
    });

    it("tray_quit_says_the_daemon_keeps_running", () => {
        const props = renderTray();
        fireEvent.click(screen.getByRole("button", { name: "Quit" }));

        const dialog = screen.getByRole("dialog", { name: "Quit confirmation" });
        expect(dialog.textContent).toContain(quitConfirmation());
        expect(dialog.textContent).toContain("daemon keeps running");

        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("dialog")).toBeNull();
        expect(props.onQuit).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole("button", { name: "Quit" }));
        fireEvent.click(screen.getByRole("button", { name: "Quit the app" }));
        expect(props.onQuit).toHaveBeenCalledTimes(1);
    });

    it("tray_hidden_window_drops_its_subscription_and_freezes_the_webview", () => {
        const hidden = reduceLifecycle(initialLifecycle(), { type: "hide", now: NOW }, true);
        expect(hidden.phase).toBe("hidden");
        expect(subscriptionActive("open")).toBe(true);
        expect(subscriptionActive(hidden.phase)).toBe(false);

        // T-056: no grace period — a hidden webview measured 122.9 MB against the 90 MB budget, so
        // the first tick after hiding destroys it.
        expect(FREEZE_AFTER_MS).toBe(0);
        const frozen = reduceLifecycle(hidden, { type: "tick", now: NOW }, true);
        expect(frozen.phase).toBe("destroyed");

        // Showing it again rebuilds the webview and resubscribes.
        expect(reduceLifecycle(frozen, { type: "show", now: NOW + 1000 }, true).phase).toBe("open");
    });

    it("tray_launch_on_demand_closes_the_app_instead_of_hiding", () => {
        const closed = reduceLifecycle(initialLifecycle(), { type: "hide", now: NOW }, false);
        expect(closed.phase).toBe("closed");
        expect(MEASURED_MB.closed).toBe(0);

        renderTray({ trayEnabled: false });
        expect(document.body.textContent).toContain("launch on demand");
        expect(screen.queryByRole("button", { name: "Open" })).toBeNull();
    });

    it("tray_measured_memory_fits_the_shipped_states_and_never_hides_the_cost", () => {
        // `scripts/measure-pss.sh` measured this stack with the shell's WebKit setting (T-056);
        // §7's budgets are what the app must show the number against.
        expect(withinBudget("open")).toBe(true);
        expect(withinBudget("destroyed")).toBe(true);
        expect(withinBudget("closed")).toBe(true);
        // The one state that cannot fit, and why it does not exist for long: a hidden webview.
        expect(withinBudget("hidden")).toBe(false);
        expect(MEASURED_MB.hidden - MEASURED_MB.destroyed).toBeGreaterThan(40);
        expect(BUDGET_MB.destroyed).toBe(90);
    });

    it("tray_notifications_only_for_open_criticals_and_highs_once", () => {
        const incidents = [
            { id: "inc_1", severity: "critical" as const, acknowledged: false },
            { id: "inc_2", severity: "high" as const, acknowledged: false },
            { id: "inc_3", severity: "medium" as const, acknowledged: false },
            { id: "inc_4", severity: "high" as const, acknowledged: true },
            { id: "inc_5", severity: "critical" as const, acknowledged: false, snoozedUntil: NOW + 60_000 },
        ];
        expect(dueNotifications(incidents, { now: NOW, alreadyNotified: [] }).map(i => i.id)).toEqual([
            "inc_1",
            "inc_2",
        ]);
        // Already notified, or the snooze expired: different answers.
        expect(dueNotifications(incidents, { now: NOW, alreadyNotified: ["inc_1"] }).map(i => i.id)).toEqual([
            "inc_2",
        ]);
        expect(
            dueNotifications(incidents, { now: NOW + 120_000, alreadyNotified: [] }).map(i => i.id),
        ).toEqual(["inc_1", "inc_2", "inc_5"]);
    });

    it("tray_deep_link_opens_the_incident_and_rejects_anything_else", () => {
        expect(parseDeepLink("agenthound://incident/inc_9f2a")).toEqual({
            ok: true,
            link: { kind: "incident", id: "inc_9f2a" },
        });
        expect(parseDeepLink("agenthound://timeline")).toEqual({ ok: true, link: { kind: "timeline" } });
        expect(parseDeepLink("agenthound://settings")).toEqual({ ok: true, link: { kind: "settings" } });

        expect(parseDeepLink("https://example.com/incident/inc_9f2a").ok).toBe(false);
        expect(parseDeepLink("agenthound://incident/not-an-id").ok).toBe(false);
        expect(parseDeepLink("agenthound://run?cmd=rm").ok).toBe(false);
        expect(parseDeepLink("agenthound://").ok).toBe(false);
    });
});

// T-155: the menu ids the shell forwards mean what §4 says, and the icon follows the model.
const LIVE: DaemonState = {
    state: "live",
    verdict: "Watching, nothing suspicious",
    posture: "ok 0",
    sensors: ["net", "file", "process"],
    gaps: [],
};

function emptyBackend(): IncidentBackend {
    return {
        timelineQuery: async () => [],
        incidentGet: async () => {
            throw new Error("no incidents in this fixture");
        },
        ack: async () => {},
        snooze: async () => {},
        exportBundle: async () => ({ path: "/tmp/bundle.json" }),
    };
}

const text = () => document.body.textContent ?? "";

function renderAppWithTray() {
    let push: (menuId: string) => void = () => {};
    const view = render(
        <App
            loadStatus={async () => LIVE}
            backend={emptyBackend()}
            subscribeDeepLink={() => () => {}}
            subscribeTray={handler => {
                push = handler;
                return () => {};
            }}
        />,
    );
    return { ...view, push: (menuId: string) => push(menuId) };
}

describe("tray menu dispatch", () => {
    it("tray_pause_from_the_menu_sets_one_hour_and_amber", async () => {
        const { container, push } = renderAppWithTray();
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        expect(container.querySelector('[aria-label="tray: calm"]')).toBeTruthy();

        act(() => push("pause"));

        await waitFor(() => expect(container.querySelector('[data-tone="amber"]')).toBeTruthy());
        expect(text()).toContain("Paused — 60 min left");
    });

    it("tray_unknown_menu_id_changes_nothing", async () => {
        const { container, push } = renderAppWithTray();
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));

        act(() => push("not-a-menu-item"));

        expect(container.querySelector('[data-tone="calm"]')).toBeTruthy();
        expect(text()).not.toContain("Paused");
        expect(text()).not.toContain("Snoozed");
    });

    it("tray_snooze_sets_its_own_hour_and_quit_keeps_the_daemon_quote", async () => {
        const { push } = renderAppWithTray();
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));

        act(() => push("snooze"));
        await waitFor(() => expect(text()).toContain("Snoozed — 60 min left"));

        act(() => push("quit"));
        await waitFor(() => expect(text()).toContain(quitConfirmation()));
        expect(text()).toContain("The daemon keeps running and keeps watching this machine.");
    });
});
