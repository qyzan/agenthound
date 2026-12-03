// T-052: the settings window for every key of `docs/desktop.md` §3, the Protection group, and the
// privacy preview. §10 "settings round-trip" and "privacy preview" gates, at the window's edge.

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Settings } from "../src/settings/Settings";
import type { SettingsBackend, SettingsSnapshot } from "../src/settings/backend";
import { CONTROLS, GROUPS, RETENTION_CLASSES } from "../src/settings/schema";

afterEach(cleanup);

const SLACK_WEBHOOK = "https://hooks.slack.com/services/T000/B000/XXXX";

const SNAPSHOT: SettingsSnapshot = {
    values: {
        "app.autostart": false,
        "app.locale": "en",
        "app.theme": "system",
        "app.tray": true,
        "scope.home": true,
        "scope.projects": ["/home/dev/work"],
        "scope.extra": [],
        "detect.preset": "balanced",
        "detect.shadow_agents": "flag",
        "inventory.allow": [],
        "sensors.high_fidelity": false,
        "canary.tokens": [{ id: "hook-1", label: "hook leak", channel: "file" }],
        "alerts.sinks": [{ type: "slack", webhook: SLACK_WEBHOOK, min_severity: "high" }],
        "alerts.default_privacy": "minimal",
        "alerts.digest": "4h",
        "alerts.quiet_hours": "23:00-07:00",
        "alerts.heartbeat_url": null,
        "alerts.no_egress": false,
        "storage.retention": {},
        "storage.export_dir": null,
        "rules.channel": "stable",
        "app.config_path": null,
        "app.log_level": "info",
    },
    sources: { "app.tray": "file", "scope.home": "env", "detect.preset": "policy" },
};

function fakeBackend(overrides: Partial<SettingsBackend> = {}): SettingsBackend {
    return {
        load: async () => SNAPSHOT,
        set: vi.fn(async () => {}),
        reset: vi.fn(async () => {}),
        testSink: vi.fn(async () => ({ ok: true })),
        openConfig: vi.fn(async () => {}),
        ...overrides,
    };
}

const text = () => document.body.textContent ?? "";

describe("settings", () => {
    it("settings_renders_every_key_of_the_spec", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelector('[data-key="app.autostart"]')).not.toBeNull());

        for (const group of GROUPS) {
            expect(screen.getByRole("region", { name: group.title })).toBeTruthy();
        }
        for (const control of CONTROLS) {
            const row = container.querySelector(`[data-key="${control.key}"]`);
            expect(row, `${control.key} is missing from the window`).not.toBeNull();
            expect(row?.textContent).toContain(control.label);
            expect(row?.textContent).toContain(control.key);
            // §3.1 rule 2: every control carries its one line of consequence.
            expect(row?.textContent).toContain(control.consequence);
        }
        for (const item of RETENTION_CLASSES) {
            expect(screen.getByLabelText(`${item.label} retention`)).toBeTruthy();
        }
        // The Protection group is shown with its v0.3 reason, not hidden and not faked as live.
        expect(screen.getByRole("region", { name: "Protection (v0.3)" }).textContent).toContain(
            "no `prevent` section yet",
        );
    });

    it("settings_saves_a_toggle_and_shows_the_new_effective_value", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const toggle = await screen.findByLabelText("Start at login");

        fireEvent.click(toggle);
        await waitFor(() => expect(backend.set).toHaveBeenCalledWith("app.autostart", true));
        await waitFor(() => expect(text()).toContain("app.autostart = true"));
        expect(text()).toContain("source: file");
    });

    it("settings_shows_where_an_override_came_from", async () => {
        render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Tray resident");
        // §3.1 rule 1: an env/policy override is visible on the control it overrides.
        expect(text()).toContain("source: env");
        expect(text()).toContain("source: policy");
        expect(text()).toContain("source: file");
    });

    it("settings_rejects_a_bad_digest_without_writing", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const digest = await screen.findByLabelText("Digest window");

        fireEvent.change(digest, { target: { value: "4 hours" } });
        fireEvent.blur(digest);
        await waitFor(() => expect(screen.getByRole("alert").textContent).toContain("use 30s, 15m, 4h or 30d"));
        expect(backend.set).not.toHaveBeenCalled();

        fireEvent.change(digest, { target: { value: "2h" } });
        fireEvent.blur(digest);
        await waitFor(() => expect(backend.set).toHaveBeenCalledWith("alerts.digest", "2h"));
    });

    it("settings_delete_all_data_needs_the_typed_phrase", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const button = await screen.findByRole("button", { name: "Delete everything" });
        expect((button as HTMLButtonElement).disabled).toBe(true);

        fireEvent.change(screen.getByLabelText("confirmation phrase"), { target: { value: "delete" } });
        expect((button as HTMLButtonElement).disabled).toBe(true);
        expect(backend.reset).not.toHaveBeenCalled();

        fireEvent.change(screen.getByLabelText("confirmation phrase"), { target: { value: "delete all data" } });
        fireEvent.click(button);
        await waitFor(() => expect(backend.reset).toHaveBeenCalledTimes(1));
    });

    it("settings_never_shows_a_channel_secret_in_plain_text", async () => {
        render(<Settings backend={fakeBackend()} />);
        await screen.findByText(/https:\/\/hook/);
        // §3.3: masked after saving, with Replace rather than an editable value.
        expect(text()).toContain("https://hook••••");
        expect(text()).not.toContain(SLACK_WEBHOOK);
    });

    it("settings_privacy_preview_minimal_has_no_path_host_or_key", async () => {
        render(<Settings backend={fakeBackend()} />);
        const select = await screen.findByLabelText("Default privacy");
        const minimal = screen.getByLabelText("privacy preview minimal");
        expect(minimal.textContent).toContain("secret-scope");
        expect(minimal.textContent).not.toContain("/home/dev");
        expect(minimal.textContent).not.toContain("api.acme-cdn.net");
        expect(minimal.textContent).not.toContain("ANTHROPIC_BASE_URL");

        fireEvent.change(select, { target: { value: "standard" } });
        const standard = await screen.findByLabelText("privacy preview standard");
        expect(standard.textContent).toContain("/home/dev/acme/.aws/credentials");
        expect(standard.textContent).toContain("ANTHROPIC_BASE_URL");
    });

    it("settings_without_a_daemon_shows_the_error_and_no_values", async () => {
        const { container } = render(<Settings />);
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("not running inside the agenthound shell");
        expect(text()).toContain("Settings unavailable");
        expect(container.querySelectorAll("[data-key]")).toHaveLength(0);
    });
});
