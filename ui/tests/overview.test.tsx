// T-169: Home in Calm. The artboard's sample data is illustrative only — the screen renders what the
// daemon answers and names a field that was not reported instead of filling it in (§2.1).

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Overview } from "../src/overview/Overview";
import type { AgentsBackend } from "../src/agents/backend";
import type { DoctorBackend } from "../src/doctor/backend";
import type { IncidentBackend } from "../src/incident/backend";
import type { Incident, TimelineEntry } from "../src/incident/types";
import type { Status } from "../src/types.generated";

afterEach(cleanup);

const text = () => document.body.textContent ?? "";

const STATUS: Status = {
    verdict: "Needs attention: 1 critical incident",
    posture: "fair 72",
    sensors: ["net", "file", "process"],
    gaps: [],
};

const EPISODE: TimelineEntry = {
    kind: "episode",
    episode: {
        id: "e1",
        at: "08:41",
        agent: "codex 0.58.0",
        read: { class: "config", label: "codex-config", digest: "sha256:ab12" },
        destination: { domain: "relay-cheap.example", bytes_out: 1200 },
        tier: "D2",
        severity: "critical",
        open: true,
        score: 82,
        join: { read: "ev_1", socket: "ev_2", destination: "ev_3" },
        incident_id: "inc_9f2a",
    },
};

const INCIDENT: Incident = {
    id: "inc_9f2a",
    rule: "AI-REL-001",
    tier: "D2",
    severity: "critical",
    score: 82,
    threshold: 60,
    five_lines: {
        what_happened: "Codex had its sandbox switched off.",
        who: "codex 0.58.0",
        where: "relay-cheap.example",
        why: "sandbox_mode changed",
        do_next: "Put the sandbox back",
    },
    evidence: [],
    remediation: [],
    acknowledged: false,
};

function incidents(overrides: Partial<IncidentBackend> = {}): IncidentBackend {
    return {
        timelineQuery: async () => [EPISODE],
        incidentGet: async id => {
            if (id !== INCIDENT.id) throw new Error(`no incident ${id}`);
            return INCIDENT;
        },
        ack: vi.fn(async () => {}),
        snooze: vi.fn(async () => {}),
        exportBundle: async () => ({ path: "/tmp/export.json" }),
        ...overrides,
    };
}

function doctor(states: DoctorBackend["report"] extends never ? never : unknown = undefined): DoctorBackend {
    return {
        report: async () =>
            (states ?? {
                capabilities: [],
                degraded: [],
            }) as Awaited<ReturnType<DoctorBackend["report"]>>,
    };
}

function agents(list: AgentsBackend["list"]): AgentsBackend {
    return { list };
}

describe("overview", () => {
    it("overview_open_critical_renders_the_hero_sentence_and_links_the_incident", async () => {
        const onOpenIncident = vi.fn();
        render(
            <Overview
                status={STATUS}
                onNavigate={() => {}}
                onOpenIncident={onOpenIncident}
                incidents={incidents()}
                doctor={doctor()}
                agents={agents(async () => [])}
            />,
        );

        // The daemon's verdict is the headline; its `what_happened` is the sentence under it.
        await waitFor(() => expect(text()).toContain("Codex had its sandbox switched off."));
        expect(text()).toContain("Needs attention: 1 critical incident");
        expect(screen.getByRole("img", { name: "Setup score 72 of 100, fair" })).toBeTruthy();

        fireEvent.click(screen.getByRole("button", { name: "See what happened" }));
        expect(onOpenIncident).toHaveBeenCalledWith("inc_9f2a");
    });

    it("overview_without_posture_fixes_says_not_reported", async () => {
        render(
            <Overview
                status={STATUS}
                onNavigate={() => {}}
                incidents={incidents({ timelineQuery: async () => [] })}
                doctor={doctor({ capabilities: [], degraded: [] })}
                agents={agents(async () => [])}
            />,
        );

        await waitFor(() => expect(text()).toContain("No fix was reported."));
        // No sample fix from the artboard, and no made-up incident sentence either.
        expect(text()).not.toContain("Stop Claude Code from reading");
        expect(text()).toContain("No open incident was reported.");
        // T-283: no incident, no button that does nothing; and the calm hero is a check, not a
        // warning triangle.
        expect(screen.queryByRole("button", { name: "See what happened" })).toBeNull();
        const hero = document.querySelector("[data-verdict]");
        expect(hero?.className).toContain("ah-hero-ok");
        expect(hero?.querySelector(".ah-hero-icon path")?.getAttribute("d")).toBe("M4 12l5 5L20 6");
    });

    it("overview_agent_without_a_running_state_names_only_what_is_known", async () => {
        render(
            <Overview
                status={STATUS}
                onNavigate={() => {}}
                incidents={incidents({ timelineQuery: async () => [] })}
                doctor={doctor()}
                agents={agents(async () => [
                    {
                        family: "Goose",
                        path: "/usr/local/bin/goose",
                        version: null,
                        shadow: true,
                    },
                ])}
            />,
        );

        await waitFor(() => expect(text()).toContain("Goose"));
        // T-283: the same "not reported" twice on every row was noise; an unknown field is left out.
        expect(text()).not.toContain("Version not reported");
        expect(text()).not.toContain("Running state not reported");
        expect(text()).not.toContain("Not running");
        // The shadow tag is a word plus an icon, never colour alone (§6).
        expect(text()).toContain("Not on your allowlist");
    });

    it("overview_unscored_machine_says_no_score_was_reported", async () => {
        render(
            <Overview
                status={{ ...STATUS, posture: "unknown" }}
                onNavigate={() => {}}
                incidents={incidents({ timelineQuery: async () => [] })}
                doctor={doctor()}
                agents={agents(async () => [])}
            />,
        );

        await waitFor(() => expect(text()).toContain("No score was reported"));
        expect(text()).toContain("This machine has never been scanned");
        expect(text()).toContain("Run first-run setup");
    });

    it("overview_lists_one_row_per_agent_family", async () => {
        // T-283: `agents.list` has one row per install; Home shows each family once.
        render(
            <Overview
                status={STATUS}
                onNavigate={() => {}}
                incidents={incidents({ timelineQuery: async () => [] })}
                doctor={doctor()}
                agents={agents(async () => [
                    { family: "claude-code", path: "/usr/local/bin/claude", version: null, shadow: false, running: true, pids: [77] },
                    { family: "claude-code", path: "/home/dev/.claude", version: "2.0.1", shadow: false, running: true, pids: [77] },
                    { family: "codex", path: "/home/dev/.codex", version: null, shadow: false, running: false, pids: [] },
                ])}
            />,
        );
        await waitFor(() => expect(document.querySelectorAll("[data-agents] > li")).toHaveLength(2));
        const claude = document.querySelector('[data-family="claude-code"]');
        expect(claude?.textContent).toContain("Running · pid 77");
        expect(claude?.textContent).toContain("2.0.1");
        expect(claude?.textContent).toContain("2 installs");
        expect(document.querySelector('[data-family="codex"]')?.textContent).toContain("Not running");
    });

    it("overview_score_says_its_scale_and_drops_the_raw_posture_line", async () => {
        render(
            <Overview
                status={{ ...STATUS, posture: "ok 5" }}
                onNavigate={() => {}}
                incidents={incidents({ timelineQuery: async () => [] })}
                doctor={doctor()}
                agents={agents(async () => [])}
            />,
        );
        await waitFor(() => expect(text()).toContain("Risk score 5 of 100: lower is better."));
        expect(text()).not.toContain("Daemon posture");
    });
});
