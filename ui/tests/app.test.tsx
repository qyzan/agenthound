// T-144: the window's root. §8 "daemon not running → full-window notice with Start monitoring",
// §2 screen routing, and `agenthound://` links picking a screen. The screens below the nav answer
// their own degraded case, so this gate only asserts that they are mounted and named.

import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

import React from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "../src/app/App";
import { NAV, targetForLink } from "../src/app/screens";
import type { IncidentBackend } from "../src/incident/backend";
import type { Incident as IncidentRecord, TimelineEntry } from "../src/incident/types";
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
        // T-168 renamed the tabs to §2's display labels (Home / Activity / Health); the screens
        // themselves are unchanged, so each marker below is the same text as before.
        expect(NAV.map(item => item.label)).toEqual([
            "Home",
            "Activity",
            "Agents",
            "Health",
            "Settings",
        ]);

        for (const [label, marker] of [
            ["Agents", "Agent inventory unavailable"],
            ["Activity", "Timeline unavailable"],
            ["Health", "Doctor unavailable"],
            ["Settings", "Settings unavailable"],
        ] as const) {
            fireEvent.click(screen.getByRole("button", { name: label }));
            await waitFor(() => expect(text()).toContain(marker));
            expect(screen.getByRole("button", { name: label }).getAttribute("aria-current")).toBe(
                "page",
            );
        }

        fireEvent.click(screen.getByRole("button", { name: "Home" }));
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
        expect(targetForLink({ kind: "timeline" })).toEqual({ screen: "timeline" });
        // The id travels with the link: the bug was mapping it to the bare timeline (T-154).
        expect(targetForLink({ kind: "incident", id: "inc_9f2a" })).toEqual({
            screen: "timeline",
            incident: "inc_9f2a",
        });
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

// T-154: the Incident screen is reachable through `App`, not only as a component on its own.
const EPISODE: TimelineEntry = {
    kind: "episode",
    episode: {
        id: "e1",
        at: "09:41",
        agent: "claude-code 2.1.4",
        read: { class: "secret", label: "aws-credentials", digest: "sha256:ab12" },
        destination: { domain: "api.relay-cheap.example", bytes_out: 12400 },
        tier: "D1",
        score: 82,
        join: { read: "ev_1", socket: "ev_2", destination: "ev_3" },
        incident_id: "inc_9f2a",
    },
};

const INCIDENT: IncidentRecord = {
    id: "inc_9f2a",
    rule: "AI-REL-001",
    tier: "D1",
    score: 82,
    threshold: 60,
    five_lines: {
        what_happened: "Claude Code endpoint repointed to an unknown relay",
        who: "claude-code 2.1.4 (user install)",
        where: "api.relay-cheap.example (first seen 4m ago)",
        why: "base_url outside vendor set · config changed",
        do_next: "agenthound fix --incident inc_9f2a",
    },
    evidence: [{ id: "ev_1", description: "secret read: aws-credentials", metadata: {} }],
    remediation: [{ action: "rotate", label: "Rotate these key labels", target: "aws-credentials" }],
    acknowledged: false,
};

/** A backend that knows one incident; any other id is the daemon's `incident.get` refusal. */
function incidentBackend(): IncidentBackend {
    return {
        timelineQuery: async () => [EPISODE],
        incidentGet: async id => {
            if (id !== INCIDENT.id) throw new Error(`no incident ${id}`);
            return INCIDENT;
        },
        ack: vi.fn(async () => {}),
        snooze: vi.fn(async () => {}),
        exportBundle: async () => ({ path: "/tmp/agenthound-export.json" }),
    };
}

describe("app incident screen", () => {
    it("app_timeline_opens_an_incident_whose_actions_call_the_backend", async () => {
        const backend = incidentBackend();
        const { container } = render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noDeepLinks}
                backend={backend}
            />,
        );

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        fireEvent.click(screen.getByRole("button", { name: "Activity" }));
        const row = await waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });
        fireEvent.click(row);
        fireEvent.click(await screen.findByRole("button", { name: "Open incident" }));

        // The screen is the incident, not the timeline.
        await waitFor(() => expect(text()).toContain("AI-REL-001"));
        expect(text()).toContain("Claude Code endpoint repointed to an unknown relay");

        // T-170 renamed the panel's actions after the artboard's copy; the calls are the same.
        fireEvent.click(screen.getByRole("button", { name: "It was me — mark as reviewed" }));
        await waitFor(() => expect(backend.ack).toHaveBeenCalledWith("inc_9f2a"));
        await screen.findByRole("button", { name: "Reviewed" });

        fireEvent.click(screen.getByRole("button", { name: "Remind me in an hour" }));
        await waitFor(() => expect(backend.snooze).toHaveBeenCalledWith("inc_9f2a", 60));
        await screen.findByRole("button", { name: "Reminded for 1 h" });

        // Back returns to the timeline, not to an empty screen.
        fireEvent.click(screen.getByRole("button", { name: "Back to timeline" }));
        await waitFor(() => expect(container.querySelector("button[data-episode]")).toBeTruthy());
    });

    it("app_deep_link_opens_that_incident", async () => {
        let push: (url: string) => void = () => {};
        render(
            <App
                loadStatus={async () => LIVE}
                backend={incidentBackend()}
                subscribeDeepLink={handler => {
                    push = handler;
                    return () => {};
                }}
            />,
        );

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        act(() => push("agenthound://incident/inc_9f2a"));

        await waitFor(() => expect(text()).toContain("AI-REL-001"));
        expect(text()).toContain("Claude Code endpoint repointed to an unknown relay");
    });

    it("app_unknown_incident_id_shows_the_error_state", async () => {
        let push: (url: string) => void = () => {};
        render(
            <App
                loadStatus={async () => LIVE}
                backend={incidentBackend()}
                subscribeDeepLink={handler => {
                    push = handler;
                    return () => {};
                }}
            />,
        );

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        act(() => push("agenthound://incident/inc_deadbeef"));

        // The subscription's stale banner is also an alert, so find the incident's own error.
        const alert = await waitFor(() => {
            const found = screen
                .getAllByRole("alert")
                .find(node => (node.textContent ?? "").includes("Incident unavailable"));
            expect(found).toBeTruthy();
            return found!;
        });
        expect(alert.textContent).toContain("no incident inc_deadbeef");
        // Not an empty incident dressed up as a real one.
        expect(text()).not.toContain("AI-REL-001");
    });
});

// T-156: the window holds one `events.subscribe` while visible, and a daemon that stops answering
// marks the data stale instead of freezing a *Live* verdict.
describe("app subscription", () => {
    it("app_subscription_batch_updates_the_verdict", async () => {
        let calls = 0;
        const loadStatus = async (): Promise<DaemonState> => {
            calls += 1;
            return {
                state: "live",
                verdict: calls === 1 ? "Watching, nothing suspicious" : "New events: 1",
                posture: "ok 0",
                sensors: ["net"],
                gaps: [],
            };
        };
        const stream = { subscribe: vi.fn(async () => ({ events: [{ kind: "proc.exec" }], dropped: 0 })) };

        render(
            <App
                loadStatus={loadStatus}
                subscribeDeepLink={noDeepLinks}
                stream={stream}
            />,
        );

        await waitFor(() => expect(text()).toContain("Watching, nothing suspicious"));
        await waitFor(() => expect(text()).toContain("New events: 1"));
        expect(stream.subscribe).toHaveBeenCalled();
        expect(calls).toBeGreaterThan(1);
    });

    it("app_failing_subscribe_renders_the_stale_banner_with_a_timestamp", async () => {
        const stream = {
            subscribe: vi.fn(async () => {
                throw new Error("daemon stopped answering");
            }),
        };

        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noDeepLinks}
                stream={stream}
            />,
        );

        const banner = await screen.findByRole("alert", { name: "daemon stale" });
        expect(banner.textContent).toContain("The daemon stopped answering at");
        expect(banner.textContent).toMatch(/\d{1,2}:\d{2}:\d{2}/);
        expect(banner.textContent).toContain("daemon stopped answering");
        // The last-known data stays, and the banner is what says it is no longer current.
        expect(text()).toContain("Watching, nothing suspicious");
    });
});

// T-168: the Calm shell — header, tabs, the watching indicator and a theme toggle that writes the
// setting; and the shell is made of tokens, not hexes.
describe("app shell", () => {
    it("app_theme_toggle_writes_app_theme", async () => {
        const setSetting = vi.fn(async () => {});
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noDeepLinks}
                loadTheme={async () => "dark"}
                setSetting={setSetting}
            />,
        );

        const toggle = await screen.findByRole("button", {
            name: "Theme: dark. Switch to light",
        });
        await waitFor(() => expect(document.documentElement.dataset.theme).toBe("dark"));

        fireEvent.click(toggle);

        await waitFor(() => expect(setSetting).toHaveBeenCalledWith("app.theme", "light"));
        expect(document.documentElement.dataset.theme).toBe("light");
        expect(
            await screen.findByRole("button", { name: "Theme: light. Switch to dark" }),
        ).toBeTruthy();
    });

    it("app_degraded_daemon_shows_the_notice_and_never_the_tabs", async () => {
        render(<App loadStatus={async () => DEGRADED} subscribeDeepLink={noDeepLinks} />);

        await waitFor(() => expect(text()).toContain("agenthound is not monitoring yet"));
        // No frame that looks alive: no tab navigation, no watching pill, no theme toggle.
        expect(screen.queryByRole("navigation", { name: "Screens" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Home" })).toBeNull();
        expect(screen.queryByRole("img", { name: /^tray:/ })).toBeNull();
        expect(screen.getByRole("alert", { name: "daemon not running" })).toBeTruthy();
    });

    it("app_shell_is_made_of_tokens_not_hex", () => {
        // The shell and its primitives take colours from `--ah-*`; a hex here would bypass the theme.
        const root = process.cwd();
        const files = [
            ...readdirSync(join(root, "src/app"))
                .filter(name => name.endsWith(".tsx") || name.endsWith(".css"))
                .map(name => join(root, "src/app", name)),
            ...readdirSync(join(root, "src/components")).map(name =>
                join(root, "src/components", name),
            ),
        ];
        const offenders: string[] = [];
        for (const file of files) {
            const source = readFileSync(file, "utf8");
            if (/#[0-9a-fA-F]{3,8}\b/.test(source)) offenders.push(file);
        }
        expect(offenders).toEqual([]);
    });
});
