// T-236: a new open critical raises one toast (`ARCHITECTURE.md` §11.5) through
// `tray/notify.ts`'s `dueNotifications`, which nothing called before — one per incident, never
// twice, and a high incident never toasts on the default preset. The toast opens the incident in
// the app. The file is named after the feature so `npm --prefix ui test -- notify` is the gate.

import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "../src/app/App";
import type { EventStream } from "../src/app/stream";
import type { IncidentBackend } from "../src/incident/backend";
import type { TimelineEntry } from "../src/incident/types";
import type { DaemonState } from "../src/ipc_client";

afterEach(cleanup);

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

// T-236: a new open critical raises one toast (§11.5) through `tray/notify.ts`'s
// `dueNotifications`, which nothing called before — one per incident, never twice, and a high
// incident never toasts on the default preset. The toast opens the incident in the app.
function criticalEpisode(id: string, severity: string, open: boolean): TimelineEntry {
    return {
        kind: "episode",
        episode: {
            id,
            at: "10:00",
            agent: "claude-code",
            read: { class: "secret.cloud", label: "~/.aws/credentials", digest: "ab12" },
            destination: { domain: "relay.example", bytes_out: 20_000 },
            tier: "D2",
            severity,
            open,
            score: 95,
            join: { read: "ev_1", socket: "ev_2", destination: "ev_3" },
            incident_id: id,
            title: `rule ${id}`,
        },
    };
}

/** One batch every pump, so `timeline.query` is re-read the way a live window re-reads it. */
function batchingStream(): EventStream {
    return { subscribe: async () => ({ events: [{}], dropped: 0 }) };
}

function renderAppWithBatches(backend: IncidentBackend) {
    return render(
        <App
            loadStatus={async () => LIVE}
            backend={backend}
            stream={batchingStream()}
            subscribeDeepLink={() => () => {}}
            subscribeTray={() => () => {}}
        />,
    );
}

describe("toasts", () => {
    it("notify_a_new_open_critical_raises_one_toast_and_the_click_opens_it", async () => {
        let entries: TimelineEntry[] = [];
        const opened: string[] = [];
        const view = renderAppWithBatches({
            ...emptyBackend(),
            timelineQuery: async () => entries,
            incidentGet: async (id: string) => {
                opened.push(id);
                throw new Error("the incident screen may not render past this point");
            },
        });
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        expect(view.container.querySelector('[data-testid="toast"]')).toBeNull();

        entries = [criticalEpisode("inc_1", "critical", true)];
        await waitFor(() =>
            expect(view.container.querySelectorAll('[data-testid="toast"]')).toHaveLength(1),
        );
        expect(text()).toContain("rule inc_1");

        act(() => {
            fireEvent.click(screen.getByRole("button", { name: /rule inc_1/ }));
        });
        await waitFor(() => expect(opened).toContain("inc_1"));
        expect(view.container.querySelector('[data-testid="toast"]')).toBeNull();
        expect(view.container.querySelector('[aria-current="page"]')?.textContent).toBe("Activity");
    });

    it("notify_the_same_incident_does_not_toast_again_on_the_next_batch", async () => {
        let entries: TimelineEntry[] = [];
        const view = renderAppWithBatches({
            ...emptyBackend(),
            timelineQuery: async () => entries,
        });
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));

        entries = [criticalEpisode("inc_2", "critical", true)];
        await waitFor(() =>
            expect(view.container.querySelector('[data-testid="toast"]')).not.toBeNull(),
        );
        act(() => {
            fireEvent.click(screen.getByRole("button", { name: "Dismiss notification" }));
        });
        expect(view.container.querySelector('[data-testid="toast"]')).toBeNull();

        // The same open incident arrives again in the batches that follow (the stream keeps
        // pumping) and it stays dismissed: one toast per incident, not one per batch.
        await act(async () => {
            await new Promise(resolve => setTimeout(resolve, 900));
        });
        expect(view.container.querySelector('[data-testid="toast"]')).toBeNull();
    });

    it("notify_a_high_incident_never_toasts_on_the_default_preset", async () => {
        let entries: TimelineEntry[] = [];
        const view = renderAppWithBatches({
            ...emptyBackend(),
            timelineQuery: async () => entries,
        });
        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));

        entries = [criticalEpisode("inc_3", "high", true)];
        // The badge proves the batch was read; the toast is what must not appear.
        await waitFor(() => expect(text()).toContain("1 open"));
        await act(async () => {
            await new Promise(resolve => setTimeout(resolve, 900));
        });
        expect(view.container.querySelector('[data-testid="toast"]')).toBeNull();
    });
});
