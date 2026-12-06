// T-055: the Doctor screen (`docs/desktop.md` §2.5, §8). The daemon reports what this machine
// reached; the screen adds the matrix, the exit-code equivalents and one copy-paste fix per gap.

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Doctor } from "../src/doctor/Doctor";
import type { DoctorBackend } from "../src/doctor/backend";
import { CAPABILITIES, FIDELITY_LABEL, type DoctorReport } from "../src/doctor/capabilities";

afterEach(cleanup);

const REPORT: DoctorReport = {
    capabilities: [
        { id: "process-tree", fidelity: "full" },
        {
            id: "file-access",
            fidelity: "medium",
            reason: "inotify only; fanotify needs root",
        },
        { id: "per-pid-sockets", fidelity: "full" },
        { id: "passive-sni", fidelity: "none", reason: "eBPF helper not installed" },
        // `full-fidelity` is deliberately absent: an unreported capability is unavailable, not full.
        { id: "default-mode", fidelity: "full" },
        { id: "fanotify-bulk-reads", fidelity: "medium", reason: "newer daemon than this screen" },
    ],
    degraded: [
        {
            id: "sink",
            title: "Slack channel misconfigured",
            detail: "the test POST returned HTTP 403",
            consequence: "alerts for that channel are not delivered; the other channels are untouched",
            fix: {
                kind: "setting",
                value: "alerts.sinks[0].webhook",
                why: "replace the revoked webhook, then press Send test",
            },
        },
        {
            id: "clock",
            title: "Clock jump",
            detail: "4m suspend at 09:20",
            consequence: "the timeline carries a gap marker and the export keeps it",
        },
    ],
};

const ALL_FULL: DoctorReport = {
    capabilities: CAPABILITIES.map(capability => ({ id: capability.id, fidelity: "full" as const })),
    degraded: [],
};

function fakeBackend(report: DoctorReport = REPORT): DoctorBackend {
    return { report: vi.fn(async () => report) };
}

const text = () => document.body.textContent ?? "";

describe("doctor", () => {
    it("doctor_renders_the_capability_matrix_and_each_sensor_state", async () => {
        const { container } = render(<Doctor backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));

        for (const capability of CAPABILITIES) {
            const row = container.querySelector(`[data-capability="${capability.id}"]`);
            expect(row, `${capability.id} missing`).not.toBeNull();
            expect(row?.textContent).toContain(capability.capability);
            expect(row?.textContent).toContain(capability.sensor);
            expect(row?.textContent).toContain(capability.sees);
            expect(row?.textContent).toContain(capability.misses);
        }
        // §2.5's quotable sentence.
        expect(text()).toContain("sensor-file: medium fidelity, polling");
        expect(text()).toContain("inotify only; fanotify needs root");
    });

    it("doctor_says_the_state_in_words_and_never_prints_an_exit_code", async () => {
        const { container, unmount } = render(<Doctor backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));
        // T-283: plain language ("N of M checks at full strength · K limitations"), no internal
        // exit code anywhere on the screen.
        expect(screen.getByLabelText("doctor summary").textContent).toContain(
            `3 of ${CAPABILITIES.length} checks at full strength · 2 limitations`,
        );
        expect(text()).not.toContain("doctor exit");
        unmount();

        const clean = render(<Doctor backend={fakeBackend(ALL_FULL)} />);
        await waitFor(() => expect(clean.container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));
        expect(screen.getByLabelText("doctor summary").textContent).toContain(
            `${CAPABILITIES.length} of ${CAPABILITIES.length} checks at full strength · no limitations`,
        );
    });

    it("doctor_gives_every_gap_one_copy_paste_fix", async () => {
        const { container } = render(<Doctor backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));

        for (const capability of CAPABILITIES) {
            const row = container.querySelector(`[data-capability="${capability.id}"]`);
            const fidelity = REPORT.capabilities.find(state => state.id === capability.id)?.fidelity ?? "none";
            const fix = row?.querySelector("[data-fix]");
            if (fidelity === "full" || !capability.upgrade) {
                // A full row needs no fix; a row with no upgrade shows no placeholder dash either.
                expect(fix, `${capability.id} needs no fix`).toBeNull();
            } else {
                expect(fix, `${capability.id} is ${fidelity} and needs a fix`).not.toBeNull();
                expect(fix?.textContent).toBe(capability.upgrade?.value);
            }
        }
        // An unreported capability is unavailable and offers its fix rather than a guess.
        expect(container.querySelector('[data-capability="full-fidelity"]')?.textContent).toContain(
            "the daemon did not report this capability",
        );
        expect(container.querySelector('[data-capability="full-fidelity"]')?.textContent).toContain(
            "agenthound sensors enable --high-fidelity",
        );
    });

    it("doctor_copies_the_fix_for_a_gap", async () => {
        const writeText = vi.fn(async () => {});
        Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

        render(<Doctor backend={fakeBackend()} />);
        await screen.findByLabelText("copy fix passive-sni");
        fireEvent.click(screen.getByLabelText("copy fix passive-sni"));

        await waitFor(() => expect(writeText).toHaveBeenCalledWith("agenthound sensors enable --high-fidelity"));
        await waitFor(() => expect(text()).toContain("copied"));
    });

    it("doctor_missing_privilege_is_shown_as_unavailable_and_never_silently_upgraded", async () => {
        const { container } = render(<Doctor backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));

        const sni = container.querySelector('[data-capability="passive-sni"]');
        expect(sni?.textContent).toContain(FIDELITY_LABEL.none);
        expect(sni?.textContent).toContain("needs root, and stays off until you run it");
        expect(sni?.textContent).not.toContain("full fidelity");
    });

    it("doctor_renders_degraded_states_with_consequence_and_fix", async () => {
        const { container } = render(<Doctor backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelectorAll("[data-degraded]").length).toBe(2));

        const sink = container.querySelector('[data-degraded="sink"]');
        expect(sink?.textContent).toContain("Slack channel misconfigured");
        expect(sink?.textContent).toContain("HTTP 403");
        expect(sink?.textContent).toContain("the other channels are untouched");
        expect(sink?.querySelector("[data-fix]")?.textContent).toBe("alerts.sinks[0].webhook");

        // A state without a fix shows its consequence and no invented command.
        const clock = container.querySelector('[data-degraded="clock"]');
        expect(clock?.textContent).toContain("gap marker");
        expect(clock?.querySelector("[data-fix]")).toBeNull();
    });

    it("doctor_flags_a_capability_this_build_does_not_know", async () => {
        render(<Doctor backend={fakeBackend()} />);
        await screen.findByText(/does not know/);
        expect(text()).toContain("fanotify-bulk-reads");
        expect(screen.queryByText(/fanotify-bulk-reads.*full fidelity/)).toBeNull();
    });

    it("doctor_without_a_daemon_shows_the_error_and_no_matrix", async () => {
        const { container } = render(<Doctor />);
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("not running inside the agenthound shell");
        expect(text()).toContain("Coverage is unknown right now");
        expect(container.querySelectorAll("[data-capability]")).toHaveLength(0);
    });

    it("doctor_knows_every_capability_the_daemon_reports_today", async () => {
        // T-283: privileged-sources, scope, profile and rules-bundle came after the first matrix;
        // the daemon's own report must not trip the "does not know" notice.
        const report: DoctorReport = {
            capabilities: [
                { id: "process-tree", fidelity: "medium", reason: "procfs poll" },
                { id: "file-access", fidelity: "full" },
                { id: "per-pid-sockets", fidelity: "medium" },
                { id: "passive-sni", fidelity: "none" },
                { id: "full-fidelity", fidelity: "none" },
                { id: "privileged-sources", fidelity: "medium", reason: "process events: poll" },
                { id: "scope", fidelity: "partial", reason: "1 of 2 path(s) watched" },
                { id: "profile", fidelity: "balanced", reason: "balanced: poll" },
                { id: "rules-bundle", fidelity: "full", reason: "stable 20261205" },
                { id: "default-mode", fidelity: "full" },
            ],
            degraded: [],
        };
        const { container } = render(<Doctor backend={fakeBackend(report)} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));
        expect(container.querySelector('[role="note"]')).toBeNull();
        expect(text()).not.toContain("does not know");
        // The profile row names a choice, not a degradation; a partial row is reduced, not full.
        expect(container.querySelector('[data-capability="profile"] [data-state]')?.getAttribute("data-state")).toBe("full");
        expect(container.querySelector('[data-capability="scope"] [data-state]')?.getAttribute("data-state")).toBe("medium");
    });

    it("doctor_names_unknown_capabilities_in_the_right_number", async () => {
        const report: DoctorReport = {
            capabilities: [{ id: "x-one", fidelity: "full" }],
            degraded: [],
        };
        const { unmount } = render(<Doctor backend={fakeBackend(report)} />);
        await screen.findByText(/1 check this version does not know \(x-one\)/);
        unmount();
        render(
            <Doctor
                backend={fakeBackend({
                    capabilities: [
                        { id: "x-one", fidelity: "full" },
                        { id: "x-two", fidelity: "full" },
                    ],
                    degraded: [],
                })}
            />,
        );
        await screen.findByText(/2 checks this version does not know \(x-one, x-two\)/);
    });

    it("doctor_cards_carry_no_exit_code_and_no_empty_placeholder", async () => {
        const { container } = render(<Doctor backend={fakeBackend(ALL_FULL)} />);
        await waitFor(() => expect(container.querySelectorAll("[data-capability]").length).toBe(CAPABILITIES.length));
        for (const card of container.querySelectorAll("[data-capability]")) {
            expect(card.textContent).not.toMatch(/exit/i);
            const bare = [...card.querySelectorAll("div")].filter(node => node.textContent?.trim() === "—");
            expect(bare).toHaveLength(0);
        }
    });
});
