// T-052: the settings window for every key of `docs/desktop.md` §3, the Protection group, and the
// privacy preview. §10 "settings round-trip" and "privacy preview" gates, at the window's edge.

import React from "react";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Settings } from "../src/settings/Settings";
import type { SettingsBackend, SettingsSnapshot } from "../src/settings/backend";
import { AGENT_FAMILIES, familyLabel } from "../src/settings/families";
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
        snoozes: vi.fn(async () => []),
        ...overrides,
    };
}

const text = () => document.body.textContent ?? "";

/** The seeded signatures on disk, so the picker table cannot drift from `rules/agents/*.toml`. */
function seededFamilies(): { family: string; display: string; paths: string[] }[] {
    const dir = join("..", "rules", "agents");
    return readdirSync(dir)
        .filter(name => name.endsWith(".toml"))
        .map(name => {
            const source = readFileSync(join(dir, name), "utf8");
            const family = /^\[family\.([^\]]+)\]/m.exec(source)?.[1];
            const display = /^display = "([^"]*)"/m.exec(source)?.[1];
            const dirs = /^config_dirs = \[([^\]]*)\]/m.exec(source)?.[1] ?? "";
            expect(family, `${name} has no [family.*] table`).toBeTruthy();
            expect(display, `${name} has no display name`).toBeTruthy();
            return { family: family as string, display: display as string, paths: [...dirs.matchAll(/"([^"]*)"/g)].map(match => match[1]) };
        });
}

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
        expect(screen.getByRole("region", { name: "Protection (coming in v0.3)" }).textContent).toContain(
            "Coming in v0.3",
        );
        // User copy, not developer notes: no ticket or ADR ids, no schema talk.
        const protection = screen.getByRole("region", { name: "Protection (coming in v0.3)" }).textContent ?? "";
        expect(protection).not.toMatch(/ADR-|T-\d{3}|schema/);
    });

    it("settings_shows_the_rules_bundle_the_daemon_reports", async () => {
        // T-232: the channel is only a promise until the bundle's date is beside it (ADR-0011 §5).
        const { container } = render(
            <Settings
                backend={fakeBackend()}
                rulesBundle="stable 20261205 (2026-12-05)"
            />,
        );
        await waitFor(() => expect(container.querySelector('[data-key="app.autostart"]')).not.toBeNull());
        const line = container.querySelector('[data-testid="rules-bundle"]');
        expect(line?.textContent).toContain("stable 20261205 (2026-12-05)");
        // Negative: a daemon that reports nothing shows no bundle line rather than an empty one.
        const bare = render(<Settings backend={fakeBackend()} />);
        expect(bare.container.querySelector('[data-testid="rules-bundle"]')).toBeNull();
    });

    it("settings_every_key_keeps_its_effective_value_and_source", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelector('[data-key="app.autostart"]')).not.toBeNull());

        for (const control of CONTROLS) {
            const row = container.querySelector(`[data-key="${control.key}"]`);
            const value = row?.querySelector(".ah-setting-value");
            expect(value, `${control.key} shows no effective value`).not.toBeNull();
            // §3.1 rule 1: the value and where it came from, on the same line, for every key.
            expect(value?.textContent).toContain(`${control.key} =`);
            expect(value?.textContent).toMatch(/source: (file|env|policy|default)/);
        }
        // A reported override wins over the built-in default, and is labelled as one.
        expect(container.querySelector('[data-key="scope.home"]')?.textContent).toContain("source: env");
        expect(container.querySelector('[data-key="app.theme"]')?.textContent).toContain("source: default");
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

    it("settings_telegram_needs_a_token_and_a_chat_id", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const platform = await screen.findByLabelText("channel platform");

        fireEvent.change(platform, { target: { value: "telegram" } });
        fireEvent.change(screen.getByLabelText("channel secret"), {
            target: { value: "123456:bot-token" },
        });
        const add = screen.getByRole("button", { name: "Add channel" }) as HTMLButtonElement;
        // A token alone is not a channel: the daemon refuses an empty chat id (T-149).
        expect(add.disabled).toBe(true);

        fireEvent.change(screen.getByLabelText("channel chat id"), { target: { value: "-100200" } });
        expect(add.disabled).toBe(false);
        fireEvent.click(add);

        await waitFor(() =>
            expect(backend.set).toHaveBeenCalledWith("alerts.sinks", [
                { type: "slack", webhook: SLACK_WEBHOOK, min_severity: "high" },
                {
                    type: "telegram",
                    token: "123456:bot-token",
                    chat_id: "-100200",
                    min_severity: "high",
                },
            ]),
        );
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

    it("settings_inventory_allow_offers_every_seeded_family", async () => {
        // T-140: the picker is the signature DB, not a second list that can drift from it.
        const seeded = seededFamilies();
        expect(seeded).toHaveLength(17);
        expect(AGENT_FAMILIES.map(entry => entry.family).sort()).toEqual(
            seeded.map(entry => entry.family).sort(),
        );
        for (const entry of seeded) {
            const mirrored = AGENT_FAMILIES.find(other => other.family === entry.family);
            expect(mirrored, `${entry.family} is missing from the picker`).toBeTruthy();
            expect(mirrored?.display).toBe(entry.display);
            expect(mirrored?.paths).toEqual(entry.paths);
        }
        expect(AGENT_FAMILIES.find(entry => entry.family === "freebuff")?.paths).toEqual([
            "~/.config/manicode",
        ]);

        render(<Settings backend={fakeBackend()} />);
        const picker = (await screen.findByLabelText("Agent allowlist families")) as HTMLSelectElement;
        const options = Array.from(picker.options);
        expect(options).toHaveLength(17);
        for (const entry of AGENT_FAMILIES) {
            const option = options.find(candidate => candidate.value === entry.family);
            expect(option, `${entry.family} is not offered`).toBeTruthy();
            expect(option?.textContent).toBe(familyLabel(entry));
        }
    });

    it("settings_inventory_allow_adds_a_family_and_still_takes_a_typed_entry", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const picker = await screen.findByLabelText("Agent allowlist families");

        fireEvent.change(picker, { target: { value: "freebuff" } });
        fireEvent.click(screen.getByRole("button", { name: "add selected Agent allowlist family" }));
        await waitFor(() => expect(backend.set).toHaveBeenCalledWith("inventory.allow", ["freebuff"]));

        // A custom install is still reachable: the free-text entry keeps working.
        const input = screen.getByLabelText("add Agent allowlist");
        fireEvent.change(input, { target: { value: "acme-agent" } });
        fireEvent.keyDown(input, { key: "Enter" });
        await waitFor(() =>
            expect(backend.set).toHaveBeenCalledWith("inventory.allow", ["freebuff", "acme-agent"]),
        );
        expect(text()).toContain("acme-agent");
    });

    it("settings_inventory_allow_writes_only_the_family_id", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const picker = await screen.findByLabelText("Agent allowlist families");
        fireEvent.change(picker, { target: { value: "cursor" } });
        fireEvent.click(screen.getByRole("button", { name: "add selected Agent allowlist family" }));

        await waitFor(() => expect(backend.set).toHaveBeenCalledTimes(1));
        const [key, value] = vi.mocked(backend.set).mock.calls[0];
        expect(key).toBe("inventory.allow");
        // The default paths are shown next to the name, never written: picking a family cannot
        // change a single thing the scan reads.
        expect(value).toEqual(["cursor"]);
        expect(JSON.stringify(value)).not.toContain("~");
    });

    // §6: a mute is visible while it runs, with the moment it ends; without one the window says
    // so rather than leaving the silence unexplained (T-222).
    it("settings_shows_a_running_snooze_with_its_end_time", async () => {
        const until = Math.floor(Date.now() / 1000) + 86_400;
        const backend = fakeBackend({
            snoozes: vi.fn(async () => [
                {
                    id: "sn-00000",
                    scope: "rule",
                    value: "AI-REL-001",
                    reason: "the team gateway, back on Monday",
                    until,
                },
            ]),
        });
        render(<Settings backend={backend} />);

        const panel = await screen.findByRole("region", { name: "Snoozes" });
        await waitFor(() => expect(panel.textContent).toContain("AI-REL-001"));
        expect(panel.textContent).toContain("rule");
        expect(panel.textContent).toContain("silent until");
        expect(panel.textContent).toContain("the team gateway, back on Monday");
        expect(panel.textContent).toContain(
            new Date(until * 1000).toLocaleString(undefined, {
                month: "short",
                day: "numeric",
                hour: "2-digit",
                minute: "2-digit",
            }),
        );
    });

    it("settings_says_nothing_is_snoozed_when_no_mute_runs", async () => {
        render(<Settings backend={fakeBackend()} />);
        await waitFor(() => expect(text()).toContain("Nothing is snoozed."));
    });
});
