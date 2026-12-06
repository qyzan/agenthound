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
import type { Episode, Incident as IncidentRecord, TimelineEntry } from "../src/incident/types";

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
    config_change: true,
};

function fakeBackend(overrides: Partial<IncidentBackend> = {}): IncidentBackend {
    return {
        timelineQuery: async () => ENTRIES,
        incidentGet: async () => INCIDENT,
        ack: vi.fn(async () => {}),
        snooze: vi.fn(async () => {}),
        exportBundle: vi.fn(async () => ({ path: "/home/dev/agenthound-export-inc_9f2a.json" })),
        allow: vi.fn(async (_kind, value, reason) => ({
            id: "al-00000",
            kind: "destination" as const,
            value,
            reason,
            who: "uid:1000",
            created_ts: "2026-12-05T10:00:00.000Z",
        })),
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

        // T-283: the line no longer shrugs ("or nothing is watching"); with no daemon to count the
        // agents it says only what it knows.
        await waitFor(() => expect(text()).toContain("Nothing suspicious has been recorded yet."));
        expect(text()).not.toContain("nothing is watching");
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
        expect(text()).toContain("Not on your allowlist");
        // T-283: a field nobody reported is left out, not repeated on every card as noise.
        expect(text()).not.toContain("Allowlist status not reported");
        expect(text()).not.toContain("Version not reported");
    });

    it("incident_agents_lists_one_card_per_family_with_its_installs", async () => {
        // T-283: `agents.list` has one row per install; the screen folds them by family.
        const backend: AgentsBackend = {
            list: async () => [
                { family: "codex", path: "/usr/local/bin/codex", version: null, shadow: false, running: true, pids: [4242] },
                { family: "codex", path: "/home/dev/.codex", version: "0.58.0", shadow: false, running: true, pids: [4242] },
                { family: "claude-code", path: "/home/dev/.claude", version: null, shadow: false, running: false, pids: [] },
            ],
        };
        const { container } = render(<Agents backend={backend} />);
        await screen.findByRole("heading", { name: "codex" });
        expect(container.querySelectorAll("[data-agent-family]")).toHaveLength(2);
        const codex = container.querySelector('[data-agent-family="codex"]');
        expect(codex?.querySelectorAll("[data-agent-path]")).toHaveLength(2);
        expect(codex?.textContent).toContain("Running · pid 4242");
        expect(codex?.textContent).toContain("0.58.0");
        expect(container.querySelector('[data-agent-family="claude-code"]')?.textContent).toContain("Not running");
    });

    it("incident_empty_timeline_says_how_many_agents_are_watched", async () => {
        const agents: AgentsBackend = {
            list: async () => [
                { family: "codex", path: "/a", version: null, shadow: false },
                { family: "codex", path: "/b", version: null, shadow: false },
                { family: "goose", path: "/c", version: null, shadow: false },
            ],
        };
        render(<Timeline agents={agents} backend={fakeBackend({ timelineQuery: async () => [] })} />);
        await waitFor(() =>
            expect(text()).toContain("Watching 2 agents — nothing suspicious recorded yet."),
        );
    });

    it("incident_timeline_without_a_daemon_shows_the_error", async () => {
        render(<Timeline />);
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("Activity unavailable");
        expect(text()).toContain("rather than a made-up quiet period");
    });
});

// T-179: an Activity row says what happened. A config incident recorded no read → destination
// pair, so it names the rule's title and the subject; the time is the stored timestamp in this
// machine's own zone, not the daemon's UTC clock.
describe("activity rows", () => {
    const TS = "2026-12-05T16:23:07.412Z";
    // Computed with the same formatter the row uses: a hard-coded zone would pass on one machine
    // and fail on another.
    const local = new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(
        new Date(TS),
    );

    const configEpisode: Episode = {
        id: "e3",
        at: "16:23",
        ts: TS,
        title: "Claude Code endpoint repointed to an unknown relay",
        subject: "~/.claude/settings.json",
        agent: "claude-code 2.1.4",
        read: { class: "-", label: "-", digest: "-" },
        destination: { domain: "-", bytes_out: 0 },
        tier: "D2",
        severity: "critical",
        open: true,
        score: 82,
        join: { read: "ev_4", socket: "-", destination: "-" },
        change: { key: "sandbox_mode", old: "workspace-write", new: "danger-full-access" },
    };

    it("incident_config_episode_names_the_title_subject_and_local_time", async () => {
        const { container } = render(
            <Timeline
                backend={fakeBackend({
                    timelineQuery: async () => [{ kind: "episode", episode: configEpisode }],
                })}
            />,
        );
        const row = await waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });

        expect(row.textContent).toContain("Claude Code endpoint repointed to an unknown relay");
        expect(row.textContent).toContain("~/.claude/settings.json");
        expect(row.textContent).toContain(local);
        const label = row.getAttribute("aria-label") ?? "";
        expect(label).toContain(local);
        expect(label).toContain("~/.claude/settings.json");
        expect(label).toContain("D2 severity, score 82");
        // The dashes the exfil shape would have drawn are gone.
        expect(row.textContent).not.toContain("· - ·");
        expect(row.textContent).not.toContain("→ - ·");
    });

    /// T-189 (audit NEW-13): a config row changed one leaf, so expanding it shows the key and
    /// old → new — not `read <id> → socket - → destination <id>`, which for a config incident only
    /// repeats the incident's own ids.
    it("activity_config_row_expands_to_the_key_and_old_to_new", async () => {
        const { container } = render(
            <Timeline
                backend={fakeBackend({
                    timelineQuery: async () => [{ kind: "episode", episode: configEpisode }],
                })}
            />,
        );
        const row = await waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });
        expect(row.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(row);

        await waitFor(() => expect(text()).toContain("sandbox_mode"));
        const change = document.querySelector("[aria-label=\"Configuration change\"]");
        expect(change).toBeTruthy();
        expect(change!.textContent).toContain("sandbox_mode");
        expect(change!.querySelector("[data-change-old]")!.textContent).toContain("workspace-write");
        expect(change!.querySelector("[data-change-new]")!.textContent).toContain(
            "danger-full-access",
        );
        // The join's dashes and the incident id it used to print twice are gone.
        expect(text()).not.toContain("→ socket");
        expect(text()).not.toContain("ev_4");
        expect(text()).toContain("no file contents and no command line");
    });

    /// Negative: an exfil row changed no leaf, so it still expands to its read → socket →
    /// destination join and carries no configuration change.
    it("activity_exfil_row_still_expands_to_its_join", async () => {
        const exfil: Episode = {
            ...(ENTRIES[0] as { kind: "episode"; episode: Episode }).episode,
            change: null,
        };
        const { container } = render(
            <Timeline
                backend={fakeBackend({
                    timelineQuery: async () => [{ kind: "episode", episode: exfil }],
                })}
            />,
        );
        const row = await waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });
        fireEvent.click(row);

        await waitFor(() => expect(text()).toContain("→ socket"));
        expect(text()).toContain("read");
        expect(text()).toContain("ev_1");
        expect(text()).toContain("ev_3");
        expect(text()).toContain("destination");
        expect(document.querySelector("[aria-label=\"Configuration change\"]")).toBeNull();
    });

    it("incident_exfil_episode_keeps_its_read_to_destination_row_and_shows_local_time", async () => {
        const exfil: Episode = {
            ...(ENTRIES[0] as { kind: "episode"; episode: Episode }).episode,
            ts: TS,
            title: "ignored: this row draws the pair",
            subject: "~/.claude/settings.json",
        };
        const { container } = render(
            <Timeline
                backend={fakeBackend({ timelineQuery: async () => [{ kind: "episode", episode: exfil }] })}
            />,
        );
        const row = await waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });

        // Unchanged: class · label · digest, then → domain · bytes, with the same announcement.
        expect(row.textContent).toContain("secret · aws-credentials · sha256:ab12");
        expect(row.textContent).toContain("→ api.relay-cheap.example · 12400 B");
        expect(row.getAttribute("aria-label")).toContain("read secret aws-credentials");
        expect(row.getAttribute("aria-label")).toContain("12400 bytes to api.relay-cheap.example");
        expect(row.textContent).not.toContain("ignored: this row draws the pair");
        // The time is the user's zone; the UTC clock is only right on a UTC machine.
        expect(row.textContent).toContain(local);
        if (local !== "16:23") expect(row.textContent).not.toContain("16:23");
    });
});

// T-181 (§2.4, `docs/design/calm/B-Incident-Dark.html`): a step is the event's local time and its
// sentence on one line, and the evidence id moves to *Technical details*.
describe("incident story", () => {
    const ID = "a1b2c3d4".repeat(8);
    const TS = "2026-12-05T08:41:17.000Z";

    function withEvidence(incident: IncidentRecord): IncidentBackend {
        return fakeBackend({ incidentGet: async () => incident });
    }

    it("incident_step_is_local_time_and_sentence_with_ids_in_technical_details", async () => {
        // Formatted with the formatter the screen uses, so the test holds in any zone.
        const local = new Intl.DateTimeFormat(undefined, {
            hour: "2-digit",
            minute: "2-digit",
        }).format(new Date(TS));
        const incident: IncidentRecord = {
            ...INCIDENT,
            snoozed_until: null,
            evidence: [
                {
                    id: ID,
                    description: "The helper rewrote Codex's settings file.",
                    metadata: {
                        kind: "file.write",
                        sensor: "file",
                        ts: TS,
                        path: "~/.codex/config.toml",
                    },
                },
            ],
        };
        const { container } = render(<Incident id="inc_9f2a" backend={withEvidence(incident)} />);

        const step = await waitFor(() => {
            const found = container.querySelector<HTMLElement>(".ah-story-step");
            expect(found).toBeTruthy();
            return found!;
        });
        expect(step.textContent).toContain(local);
        expect(step.textContent).toContain("The helper rewrote Codex's settings file.");
        expect(step.textContent).not.toContain(ID);

        // The id lives in Technical details, and no 64-hex id is left outside it.
        const technical = container.querySelector('[aria-label="Technical details"]');
        expect(technical?.textContent).toContain(ID);
        const copy = container.cloneNode(true) as HTMLElement;
        copy.querySelector('[aria-label="Technical details"]')?.remove();
        expect(copy.innerHTML).not.toMatch(/[0-9a-f]{64}/);
    });

    it("incident_snoozed_until_later_leaves_no_enabled_reminder", async () => {
        const until = Math.floor(Date.now() / 1000) + 3600;
        render(
            <Incident
                id="inc_9f2a"
                backend={withEvidence({ ...INCIDENT, snoozed_until: until })}
            />,
        );

        const reminder = await screen.findByRole("button", { name: /^Reminded until/ });
        expect((reminder as HTMLButtonElement).disabled).toBe(true);
        expect(reminder.textContent).toContain(
            new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(
                new Date(until * 1000),
            ),
        );
        // The enabled reminder is gone, not merely relabelled.
        expect(screen.queryByRole("button", { name: "Remind me in an hour" })).toBeNull();
    });

    // T-220: §6.1's allow action exists only where the daemon can act on it — a D3/D4 finding
    // with a destination in its config delta — and the reason is required before the call.
    it("incident_allow_needs_a_reason_and_is_offered_only_for_d3_d4", async () => {
        const backend = fakeBackend({
            incidentGet: async () => ({
                ...INCIDENT,
                rule: "AI-EXF-014",
                tier: "D3",
                severity: "high",
                evidence: [
                    ...INCIDENT.evidence,
                    {
                        id: "ev_7",
                        description: "config change: base_url",
                        metadata: {
                            key: "env.ANTHROPIC_BASE_URL",
                            old: "https://api.anthropic.com",
                            new: "https://llm.corp.example",
                            path: "~/.claude/settings.json",
                        },
                    },
                ],
            }),
        });
        render(<Incident id="inc_9f2a" backend={backend} />);

        const button = await screen.findByRole("button", { name: "Allow this destination" });
        expect(button.hasAttribute("disabled")).toBe(true);

        fireEvent.change(screen.getByLabelText(/This destination yours/), {
            target: { value: "the company gateway" },
        });
        expect(button.hasAttribute("disabled")).toBe(false);
        fireEvent.click(button);

        await waitFor(() =>
            expect(backend.allow).toHaveBeenCalledWith(
                "destination",
                "https://llm.corp.example",
                "the company gateway",
            ),
        );
        await waitFor(() => expect(text()).toContain("Allowed https://llm.corp.example"));
    });

    it("incident_allow_is_not_offered_for_a_d1_or_d2_finding", async () => {
        // The fixture incident is D1: certainty is never suppressible (§6.1).
        render(<Incident id="inc_9f2a" backend={fakeBackend()} />);
        await screen.findByRole("button", { name: "It was me — mark as reviewed" });
        expect(screen.queryByRole("button", { name: "Allow this destination" })).toBeNull();
    });
});

// T-264 (audit NEW-18): an exfil card names its destination and draws the arrow only when a
// destination was cited; the "did you change this yourself" line is for a configuration change.
describe("exfil card", () => {
    const TS = "2026-12-06T08:00:00.000Z";
    const exfilEpisode: Episode = {
        id: "e4",
        at: "08:00",
        ts: TS,
        title: "Credential read then upload",
        subject: "~/.aws/credentials",
        agent: "claude-code",
        read: { class: "secret", label: "aws-credentials", digest: "sha256:ef56" },
        destination: { domain: "127.0.0.1:4242", bytes_out: 20001 },
        tier: "D3",
        severity: "critical",
        open: true,
        score: 85,
        join: { read: "ev_1", socket: "-", destination: "ev_2" },
        incident_id: "inc_exf1",
    };
    // CRED-002: a stranger read with no upload, so no destination was cited.
    const strangerEpisode: Episode = {
        ...exfilEpisode,
        id: "e5",
        agent: "-",
        destination: { domain: "-", bytes_out: 0 },
        incident_id: "inc_cred2",
    };

    async function rowFor(episode: Episode) {
        const { container } = render(
            <Timeline
                backend={fakeBackend({ timelineQuery: async () => [{ kind: "episode", episode }] })}
            />,
        );
        return waitFor(() => {
            const found = container.querySelector<HTMLButtonElement>("button[data-episode]");
            expect(found).toBeTruthy();
            return found!;
        });
    }

    it("exfil_episode_names_its_destination_and_bytes", async () => {
        const row = await rowFor(exfilEpisode);
        expect(row.textContent).toContain("→ 127.0.0.1:4242 · 20001");
        expect(row.getAttribute("aria-label")).toContain("20001 bytes to 127.0.0.1:4242");
    });

    /// Negative: a stranger read with no destination draws no arrow and no `0 B to -`.
    it("cred_episode_without_a_destination_draws_no_arrow", async () => {
        const row = await rowFor(strangerEpisode);
        expect(row.textContent).toContain("secret · aws-credentials · sha256:ef56");
        expect(row.textContent).not.toContain("→");
        expect(row.textContent).not.toContain("0 B");
        expect(row.getAttribute("aria-label")).not.toContain("to -");
    });

    it("exfil_incident_does_not_ask_whether_the_user_changed_it", async () => {
        render(
            <Incident
                id="inc_exf1"
                backend={fakeBackend({
                    incidentGet: async () => ({
                        ...INCIDENT,
                        id: "inc_exf1",
                        rule: "AI-EXF-014",
                        config_change: false,
                        remediation: [
                            {
                                action: "rotate",
                                label: "Rotate the keys in ~/.aws/credentials",
                                target: "~/.aws/credentials",
                            },
                        ],
                    }),
                })}
            />,
        );
        await screen.findByText(/Rotate the keys in ~\/.aws\/credentials/);
        expect(text()).not.toContain("Did you change this yourself");
    });

    /// Negative for the line above: a configuration change still asks.
    it("config_incident_still_asks_whether_the_user_changed_it", async () => {
        render(<Incident id="inc_9f2a" backend={fakeBackend()} />);
        await screen.findByText(/Rotate these key labels/);
        expect(text()).toContain("Did you change this yourself? If not, undo it.");
    });
});
