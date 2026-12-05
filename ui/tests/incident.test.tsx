// T-053: Timeline and Incident (`docs/desktop.md` §2.3–2.4). Rows carry metadata only, the five
// lines are the alert contract, evidence is referenced by id, remediation is ordered and
// reversible, and the export honours the privacy toggle.

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Agents } from "../src/agents/Agents";
import type { AgentsBackend } from "../src/agents/backend";
import { Incident } from "../src/incident/Incident";
import { Timeline } from "../src/incident/Timeline";
import type { IncidentBackend } from "../src/incident/backend";
import type { Incident as IncidentRecord, TimelineEntry } from "../src/incident/types";

afterEach(cleanup);

// A value that must never reach the screen: the screens read metadata, not contents.
const SECRET_CONTENTS = "AKIAIOSFODNN7EXAMPLE";

const ENTRIES: TimelineEntry[] = [
    {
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
    },
    { kind: "gap", gap: { at: "09:20", duration: "4m", reason: "suspend/resume" } },
    {
        kind: "episode",
        episode: {
            id: "e2",
            at: "09:12",
            agent: "claude-code 2.1.4",
            read: { class: "config", label: "settings.json", digest: "sha256:cd34" },
            destination: { domain: "api.anthropic.com", bytes_out: 512 },
            tier: "D2",
            score: 40,
            join: { read: "ev_4", socket: "ev_5", destination: "ev_6" },
        },
    },
];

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
    evidence: [
        {
            id: "ev_1",
            description: "secret read: aws-credentials",
            metadata: { class: "secret", path_class: "secret-scope", digest: "sha256:ab12" },
        },
        {
            id: "ev_2",
            description: "socket connect: 443",
            metadata: { socket: "tcp:…:443", bytes_out: "12400" },
        },
        {
            id: "ev_3",
            description: "dns query: api.relay-cheap.example",
            metadata: { domain: "api.relay-cheap.example", first_seen: "4m ago" },
        },
    ],
    remediation: [
        {
            action: "rotate",
            label: "Rotate these key labels",
            target: "aws-credentials",
            command: "agenthound keys rotate aws-credentials",
        },
        {
            action: "restore-config",
            label: "Restore the config delta",
            target: "~/.claude/settings.json",
            command: "agenthound config restore --file ~/.claude/settings.json",
        },
        {
            action: "uninstall",
            label: "Uninstall this install path",
            target: "/home/dev/.acme",
            command: "agenthound install remove --path /home/dev/.acme",
        },
    ],
    acknowledged: false,
};

function fakeBackend(overrides: Partial<IncidentBackend> = {}): IncidentBackend {
    return {
        timelineQuery: async () => ENTRIES,
        incidentGet: async () => INCIDENT,
        ack: vi.fn(async () => {}),
        snooze: vi.fn(async () => {}),
        exportBundle: vi.fn(async () => ({ path: "/home/dev/agenthound-export-inc_9f2a.json" })),
        ...overrides,
    };
}

const text = () => document.body.textContent ?? "";

describe("incident", () => {
    it("incident_timeline_rows_are_newest_first_and_expand_to_evidence_ids", async () => {
        const onOpenIncident = vi.fn();
        const { container } = render(<Timeline backend={fakeBackend()} onOpenIncident={onOpenIncident} />);

        await waitFor(() => expect(container.querySelectorAll("button[data-episode]").length).toBe(2));
        const rows = container.querySelectorAll<HTMLButtonElement>("button[data-episode]");
        expect(rows[0].dataset.episode).toBe("e1");
        expect(rows[1].dataset.episode).toBe("e2");
        // T-056: the accessible name is the row's summary, not its id (§6).
        expect(rows[0].getAttribute("aria-label")).toContain("claude-code 2.1.4");
        expect(rows[0].getAttribute("aria-label")).toContain("api.relay-cheap.example");

        // Collapsed row: time, agent, read (class, label, digest prefix), destination, tier, score.
        expect(rows[0].textContent).toContain("09:41");
        expect(rows[0].textContent).toContain("claude-code 2.1.4");
        expect(rows[0].textContent).toContain("secret · aws-credentials · sha256:ab12");
        expect(rows[0].textContent).toContain("api.relay-cheap.example · 12400 B");
        expect(rows[0].textContent).toContain("D1 · 82");

        fireEvent.click(rows[0]);
        await waitFor(() => expect(text()).toContain("read")); // expanded join is on screen
        expect(text()).toContain("ev_1");
        expect(text()).toContain("ev_2");
        expect(text()).toContain("ev_3");
        expect(text()).toContain("no file contents and no command line");
        expect(text()).not.toContain(SECRET_CONTENTS);

        fireEvent.click(screen.getByRole("button", { name: "Open incident" }));
        expect(onOpenIncident).toHaveBeenCalledWith("inc_9f2a");
    });

    it("incident_timeline_marks_a_gap_inline_between_rows", async () => {
        const { container } = render(<Timeline backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("ol > li").length).toBe(3));

        const cells = Array.from(container.querySelectorAll("ol > li")).map(li => li.textContent ?? "");
        const gap = cells.findIndex(cell => cell.includes("no events for 4m"));
        expect(gap).toBe(1);
        expect(cells[gap]).toContain("suspend/resume");
        expect(cells[gap]).toContain("blind, not quiet");
    });

    it("incident_summary_has_the_five_lines_and_the_evidence_count", async () => {
        render(<Incident id="inc_9f2a" backend={fakeBackend()} />);
        // T-170: the sentence is the title; the contract below it carries the other four lines.
        expect(
            await screen.findByRole("heading", {
                level: 1,
                name: "Claude Code endpoint repointed to an unknown relay",
            }),
        ).toBeTruthy();

        for (const [label, value] of [
            ["who", INCIDENT.five_lines.who],
            ["where", INCIDENT.five_lines.where],
            ["why", INCIDENT.five_lines.why],
            ["next", INCIDENT.five_lines.do_next],
        ] as const) {
            expect(text()).toContain(label);
            expect(text()).toContain(value);
        }
        expect(text()).toContain("evidence 3 events");

        // Technical details: rule, tier, score contribution and the threshold it crossed.
        expect(text()).toContain("AI-REL-001");
        expect(text()).toContain("D1");
        expect(text()).toContain("82 · threshold 60 (contribution 22)");
        expect(screen.getByText("Technical details")).toBeTruthy();
    });

    it("incident_evidence_expands_to_metadata_and_never_to_contents", async () => {
        const { container } = render(<Incident id="inc_9f2a" backend={fakeBackend()} />);
        const row = await screen.findByRole("button", { name: "evidence ev_1" });
        expect(row.textContent).toContain("ev_1");
        expect(row.textContent).toContain("secret read: aws-credentials");

        const before = container.querySelectorAll("dd").length;
        fireEvent.click(row);
        await waitFor(() => expect(container.querySelectorAll("dd").length).toBeGreaterThan(before));
        expect(text()).toContain("secret-scope");
        expect(text()).not.toContain(SECRET_CONTENTS);
    });

    it("incident_remediation_is_ordered_and_reversible", async () => {
        const writeText = vi.fn(async () => {});
        Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

        const { container } = render(<Incident id="inc_9f2a" backend={fakeBackend()} />);
        await screen.findByText(/Rotate these key labels/);

        const steps = Array.from(container.querySelectorAll('[aria-label="Remediation"] ol > li')).map(
            li => li.textContent ?? "",
        );
        expect(steps).toHaveLength(3);
        expect(steps[0]).toContain("rotate");
        expect(steps[1]).toContain("restore-config");
        expect(steps[2]).toContain("uninstall");
        expect(text()).toContain("Every step is reversible and user-run");

        fireEvent.click(screen.getByRole("button", { name: "copy rotate command" }));
        await waitFor(() =>
            expect(writeText).toHaveBeenCalledWith("agenthound keys rotate aws-credentials"),
        );
        await waitFor(() => expect(text()).toContain("copied"));

        // No silent block: the screen offers no block/quarantine action at all.
        expect(screen.queryByRole("button", { name: /block|quarantine/i })).toBeNull();
    });

    it("incident_config_delta_renders_both_diff_lines_with_their_markers", async () => {
        const changed = fakeBackend({
            incidentGet: async () => ({
                ...INCIDENT,
                rule: "AI-REL-001",
                evidence: [
                    {
                        id: "ev_1",
                        description: "config change: env.ANTHROPIC_BASE_URL",
                        metadata: {
                            path: "~/.codex/config.toml",
                            key: "env.ANTHROPIC_BASE_URL",
                            old: "https://api.anthropic.com",
                            new: "https://relay.invalid",
                        },
                    },
                ],
            }),
        });
        const { container } = render(<Incident id="inc_9f2a" backend={changed} />);

        await screen.findByRole("figure", { name: "Configuration change" });
        const removed = container.querySelector("[data-diff-removed]");
        const added = container.querySelector("[data-diff-added]");
        expect(removed?.textContent).toContain("−");
        expect(removed?.textContent).toContain("https://api.anthropic.com");
        expect(added?.textContent).toContain("+");
        expect(added?.textContent).toContain("https://relay.invalid");
        // The markers are text, so the two lines differ without colour (§6).
        expect(removed?.textContent?.[0]).not.toBe(added?.textContent?.[0]);
    });

    it("incident_without_remediation_shows_no_restore_button", async () => {
        const empty = fakeBackend({
            incidentGet: async () => ({ ...INCIDENT, remediation: [] }),
        });
        render(<Incident id="inc_9f2a" backend={empty} />);

        await screen.findByText("No remediation step was reported.");
        // T-174: the panel offers only what the daemon listed; an empty list offers nothing.
        expect(screen.queryByRole("button", { name: /restore|rotate|remove|uninstall/i })).toBeNull();
    });

    it("incident_export_sends_paths_only_when_the_toggle_is_on", async () => {
        const backend = fakeBackend();
        render(<Incident id="inc_9f2a" backend={backend} />);
        const button = await screen.findByRole("button", { name: "Export a safe report" });

        fireEvent.click(button);
        await waitFor(() =>
            expect(backend.exportBundle).toHaveBeenCalledWith("inc_9f2a", { include_paths: false }),
        );
        await waitFor(() => expect(text()).toContain("written to /home/dev/agenthound-export-inc_9f2a.json"));

        fireEvent.click(screen.getByRole("checkbox"));
        fireEvent.click(button);
        await waitFor(() =>
            expect(backend.exportBundle).toHaveBeenLastCalledWith("inc_9f2a", { include_paths: true }),
        );
    });

    it("incident_acknowledge_waits_for_the_daemon", async () => {
        const backend = fakeBackend({ ack: vi.fn(async () => {}) });
        render(<Incident id="inc_9f2a" backend={backend} />);
        const button = await screen.findByRole("button", { name: "It was me — mark as reviewed" });
        fireEvent.click(button);
        await waitFor(() => expect(backend.ack).toHaveBeenCalledWith("inc_9f2a"));
        await waitFor(() => expect(screen.getByRole("button", { name: "Reviewed" })).toBeTruthy());
    });

    it("incident_refused_acknowledge_stays_open_and_shows_why", async () => {
        const backend = fakeBackend({
            ack: vi.fn(async () => {
                throw new Error("daemon refused: incident not found");
            }),
        });
        render(<Incident id="inc_9f2a" backend={backend} />);
        fireEvent.click(await screen.findByRole("button", { name: "It was me — mark as reviewed" }));

        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("incident not found");
        expect(screen.getByRole("button", { name: "It was me — mark as reviewed" })).toBeTruthy();
    });

    it("incident_without_a_daemon_shows_the_error_and_nothing_else", async () => {
        const { container } = render(<Incident id="inc_9f2a" />);
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("not running inside the agenthound shell");
        expect(screen.queryByRole("region", { name: "Summary" })).toBeNull();
        expect(container.querySelectorAll("dd")).toHaveLength(0);
    });

    it("incident_gap_renders_as_a_marked_blind_period", async () => {
        render(<Timeline backend={fakeBackend()} />);

        const gap = await screen.findByRole("note");
        // Marked, labelled and hatched by class, so a blind window is not read as a quiet one.
        expect(gap.className).toContain("ah-gap");
        expect(gap.textContent).toContain("Blind period");
        expect(gap.textContent).toContain("no events for 4m");
        expect(gap.textContent).toContain("blind, not quiet");
    });

    it("incident_empty_timeline_keeps_the_nothing_is_happening_line", async () => {
        render(<Timeline backend={fakeBackend({ timelineQuery: async () => [] })} />);

        await waitFor(() =>
            expect(text()).toContain("Nothing is happening, or nothing is watching."),
        );
        // No rows dressed up as a quiet period, and no invented gap either.
        expect(text()).not.toContain("no events for");
    });

    it("incident_agents_cards_show_version_channel_and_the_shadow_tag", async () => {
        const backend: AgentsBackend = {
            list: async () => [
                { family: "codex", path: "/home/dev/.codex", version: "0.58.0", channel: "npm", shadow: false },
                { family: "goose", path: "/usr/local/bin/goose", version: null, shadow: true },
            ],
        };
        const { container } = render(<Agents backend={backend} />);

        await screen.findByRole("heading", { name: "codex" });
        const cards = container.querySelectorAll("[data-agent-path]");
        expect(cards).toHaveLength(2);
        expect(text()).toContain("0.58.0");
        expect(text()).toContain("npm");
        // A field the daemon did not send is named, not filled in with the artboard's sample.
        expect(text()).toContain("not reported");
        expect(text()).toContain("Not on your allowlist");
        expect(text()).toContain("Allowlist status not reported");
    });

    it("incident_timeline_without_a_daemon_shows_the_error", async () => {
        render(<Timeline />);
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("Timeline unavailable");
        expect(text()).toContain("rather than a made-up quiet period");
    });
});
