// T-051: the first-run wizard, four steps, channel skippable, `scan.start` progress.
// §10 "wizard" gate: consent → scan → skip channel → monitoring, with nothing invented when the
// daemon does not answer (`docs/desktop.md` §3.5, §8).

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Wizard } from "../src/wizard/Wizard";
import type { ScanProgress, ScanSummary, WizardBackend } from "../src/wizard/backend";

afterEach(cleanup);

const text = () => document.body.textContent ?? "";

function fakeBackend(overrides: Partial<WizardBackend> = {}): WizardBackend {
    return {
        startScan: async (onProgress?: (progress: ScanProgress) => void) => {
            onProgress?.({ scanned: 2, total: 2 });
            return { agents: 3, sensors: 6, gaps: 1 };
        },
        cancelScan: vi.fn(async () => {}),
        saveChannel: vi.fn(async () => {}),
        testChannel: vi.fn(async () => {}),
        ...overrides,
    };
}

function consentAndNext() {
    fireEvent.click(screen.getByLabelText(/I understand and consent/));
    fireEvent.click(screen.getByRole("button", { name: "Next" }));
}

describe("wizard", () => {
    it("wizard_reaches_monitoring_after_a_scan_and_a_skipped_channel", async () => {
        const onComplete = vi.fn();
        const backend = fakeBackend();
        render(<Wizard backend={backend} onComplete={onComplete} />);

        // Step 2 cannot be passed without a scan: the summary's counts are its result.
        expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));
        await waitFor(() => expect(text()).toContain("Agents found: 3"));
        expect(text()).toContain("Sensors active: 6");
        expect(text()).toContain("Gaps detected: 1");

        fireEvent.click(screen.getByRole("button", { name: "Next" }));
        // Step 3 is skippable and saves nothing when skipped.
        fireEvent.click(screen.getByRole("button", { name: "Skip" }));
        expect(text()).toContain("Alert channel: None (skipped)");
        expect(text()).toContain("Monitoring now active");
        expect(backend.saveChannel).not.toHaveBeenCalled();

        fireEvent.click(screen.getByRole("button", { name: "Start monitoring" }));
        expect(onComplete).toHaveBeenCalledTimes(1);
        expect(onComplete.mock.calls[0][0]).toMatchObject({
            scanCounts: { agents: 3, sensors: 6, gaps: 1 },
            channelType: null,
            scanComplete: true,
        });
    });

    it("wizard_channel_write_carries_the_value_and_tests_the_sink_it_saved", async () => {
        const backend = fakeBackend();
        render(<Wizard backend={backend} />);

        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));
        await waitFor(() => expect(text()).toContain("Agents found: 3"));
        fireEvent.click(screen.getByRole("button", { name: "Next" }));

        // Picking a channel collects its one field; nothing is written until *Send test*.
        fireEvent.click(screen.getByLabelText("File sink (local JSONL)"));
        expect(backend.saveChannel).not.toHaveBeenCalled();
        fireEvent.change(screen.getByLabelText("Alert log path"), {
            target: { value: "/tmp/agenthound-test/alerts.jsonl" },
        });
        fireEvent.click(screen.getByRole("button", { name: "Send test alert" }));

        await waitFor(() =>
            expect(backend.saveChannel).toHaveBeenCalledWith(
                "file",
                "/tmp/agenthound-test/alerts.jsonl",
                // The step always passes its chat id slot; only Telegram uses it (T-149).
                "",
            ),
        );
        expect(backend.testChannel).toHaveBeenCalledWith("file");
        await waitFor(() => expect(text()).toContain("✓ Test sent"));
    });

    it("wizard_telegram_collects_the_chat_id_before_saving", async () => {
        const backend = fakeBackend();
        render(<Wizard backend={backend} />);

        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));
        await waitFor(() => expect(text()).toContain("Agents found: 3"));
        fireEvent.click(screen.getByRole("button", { name: "Next" }));

        fireEvent.click(screen.getByLabelText("Telegram bot"));
        fireEvent.change(screen.getByLabelText("Bot token"), { target: { value: "123:abc" } });
        fireEvent.click(screen.getByRole("button", { name: "Send test alert" }));
        // No chat id yet: nothing is written, and the step says what it needs.
        await waitFor(() =>
            expect(screen.getByRole("alert").textContent).toContain("chat id"),
        );
        expect(backend.saveChannel).not.toHaveBeenCalled();

        fireEvent.change(screen.getByLabelText("Chat id"), { target: { value: "-100200" } });
        fireEvent.click(screen.getByRole("button", { name: "Send test alert" }));
        await waitFor(() =>
            expect(backend.saveChannel).toHaveBeenCalledWith("telegram", "123:abc", "-100200"),
        );
        expect(backend.testChannel).toHaveBeenCalledWith("telegram");
    });

    it("wizard_shows_the_scan_progress_it_is_given", async () => {
        let finish: (summary: ScanSummary) => void = () => {};
        const backend = fakeBackend({
            startScan: (onProgress?: (progress: ScanProgress) => void) => {
                onProgress?.({ scanned: 1, total: 4 });
                return new Promise<ScanSummary>(resolve => {
                    finish = resolve;
                });
            },
        });
        render(<Wizard backend={backend} />);

        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));
        await waitFor(() => expect(text()).toContain("1 of 4 scanned"));

        finish({ agents: 1, sensors: 2, gaps: 0 });
        await waitFor(() => expect(text()).toContain("Agents found: 1"));
        expect(text()).not.toContain("1 of 4 scanned");
    });

    it("wizard_blocks_on_a_refused_scan_and_claims_nothing", async () => {
        // The real backend: no shell here, so the IPC call fails the way it does in a browser.
        render(<Wizard />);
        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));

        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("not running inside the agenthound shell");
        expect((screen.getByRole("button", { name: "Next" }) as HTMLButtonElement).disabled).toBe(true);
        expect(text()).not.toContain("Monitoring now active");
        expect(text()).not.toContain("Agents found:");
    });

    it("wizard_cancelled_scan_never_claims_monitoring", async () => {
        const backend = fakeBackend({
            startScan: () => new Promise<ScanSummary>(() => {}),
        });
        render(<Wizard backend={backend} />);

        consentAndNext();
        fireEvent.click(screen.getByRole("button", { name: "Start scan" }));
        await waitFor(() => expect(text()).toContain("Scanning…"));
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(text()).toContain("Scan cancelled"));

        fireEvent.click(screen.getByRole("button", { name: "Next" }));
        fireEvent.click(screen.getByRole("button", { name: "Skip" }));
        expect(text()).toContain("Not monitoring yet");
        expect(text()).not.toContain("Monitoring now active");
    });
});
