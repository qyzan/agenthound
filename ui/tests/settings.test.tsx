// T-052: the settings window for every key of `docs/desktop.md` §3, the Protection group, and the
// privacy preview. §10 "settings round-trip" and "privacy preview" gates, at the window's edge.

import React from "react";
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { Settings } from "../src/settings/Settings";
import type { SettingsBackend, SettingsSnapshot } from "../src/settings/backend";
import { DAEMON_STOPPED_EVENT } from "../src/settings/backend";
import { AGENT_FAMILIES, familyLabel } from "../src/settings/families";
import { contrastRatio } from "../src/theme/contrast";
import { THEMES } from "../src/theme/tokens";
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

/** T-287: one section is visible at a time; the others stay mounted but hidden. */
const openTab = (name: string) => fireEvent.click(screen.getByRole("tab", { name }));
/** The raw key, value and source are hidden until the Advanced switch is on. */
const showConfigKeys = () => {
    openTab("Advanced");
    fireEvent.click(screen.getByRole("switch", { name: "Show config keys" }));
};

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

describe("settings sections (T-287)", () => {
    it("settings_shows_one_section_at_a_time_behind_the_sub_tabs", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Start at login");
        const tabs = screen.getAllByRole("tab").map(tab => tab.textContent);
        expect(tabs).toEqual([
            "General",
            "Monitoring",
            "Detection",
            "Alerts",
            "Data & privacy",
            "Advanced",
            "Coming soon",
        ]);
        const visible = () => [...container.querySelectorAll('[role="tabpanel"]')].filter(p => !p.hasAttribute("hidden"));
        expect(visible()).toHaveLength(1);
        expect(screen.getByRole("tab", { name: "General" }).getAttribute("aria-selected")).toBe("true");
        openTab("Alerts");
        expect(visible()).toHaveLength(1);
        expect(visible()[0].querySelector('[data-key="alerts.sinks"]')).not.toBeNull();
        expect(screen.getByRole("tab", { name: "General" }).getAttribute("aria-selected")).toBe("false");
    });

    it("settings_hides_config_keys_until_the_advanced_switch_is_on", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Start at login");
        expect(text()).not.toContain("app.autostart =");
        expect(text()).not.toContain("source:");
        expect(container.querySelectorAll(".ah-setting-source")).toHaveLength(0);
        showConfigKeys();
        expect(text()).toContain("app.autostart =");
        expect(screen.getByRole("switch", { name: "Show config keys" }).getAttribute("aria-checked")).toBe("true");
    });

    it("settings_editable_lists_are_boxed_lists_with_a_remove_and_an_add_row", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Start at login");
        const row = container.querySelector('[data-key="scope.projects"]')!;
        const rows = row.querySelectorAll("ul.ah-box li.ah-box-row");
        // /home/dev/work, then the Add… row last.
        expect(rows.length).toBeGreaterThanOrEqual(2);
        expect(rows[0].textContent).toContain("/home/dev/work");
        expect(rows[0].querySelector('[aria-label="remove /home/dev/work"]')).not.toBeNull();
        expect(rows[rows.length - 1].textContent).toContain("Add…");
    });

    it("settings_channels_form_opens_from_an_add_channel_row_and_closes_when_added", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        await screen.findByLabelText("Start at login");
        openTab("Alerts");
        expect(screen.queryByLabelText("channel platform")).toBeNull();
        const trigger = screen.getByRole("button", { name: "Add channel…" });
        expect(trigger.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(trigger);
        expect(trigger.getAttribute("aria-expanded")).toBe("true");
        fireEvent.change(screen.getByLabelText("channel secret"), { target: { value: "/tmp/alerts.jsonl" } });
        fireEvent.click(screen.getByRole("button", { name: "Add channel" }));
        await waitFor(() => expect(backend.set).toHaveBeenCalled());
        await waitFor(() => expect(screen.queryByLabelText("channel platform")).toBeNull());
    });

    it("settings_danger_zone_is_last_in_data_and_the_phrase_still_gates_it", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Start at login");
        openTab("Data & privacy");
        const panel = container.querySelector("#settings-panel-data")!;
        const sections = panel.querySelectorAll("section");
        expect(sections[sections.length - 1].getAttribute("aria-label")).toBe("Danger zone");
        // The delete row is only in the danger zone, never among the ordinary rows.
        expect(sections[0].querySelector('[data-key="storage.reset"]')).toBeNull();
        expect(sections[sections.length - 1].querySelector('[data-key="storage.reset"]')).not.toBeNull();
        expect((screen.getByRole("button", { name: "Delete everything" }) as HTMLButtonElement).disabled).toBe(true);
    });

    it("settings_switch_keys_and_danger_colours_stay_readable_in_both_themes", () => {
        for (const name of ["dark", "light"] as const) {
            const theme = THEMES[name];
            for (const surface of [theme.surface, theme.raised, theme.ground]) {
                expect(contrastRatio(theme.critical.text, surface), `${name} danger text`).toBeGreaterThanOrEqual(4.5);
            }
            // The switch: the track is findable against the page and the thumb against the track.
            expect(contrastRatio(theme.link, theme.surface), `${name} switch on`).toBeGreaterThanOrEqual(3);
            expect(contrastRatio(theme.ground, theme.link), `${name} thumb on`).toBeGreaterThanOrEqual(3);
            expect(contrastRatio(theme.textMuted, theme.raised), `${name} switch off`).toBeGreaterThanOrEqual(3);
        }
    });
});

describe("settings", () => {
    it("settings_renders_every_key_of_the_spec", async () => {
        const { container } = render(<Settings backend={fakeBackend()} />);
        await waitFor(() => expect(container.querySelector('[data-key="app.autostart"]')).not.toBeNull());

        for (const group of GROUPS) {
            expect(screen.getByRole("tab", { name: group.title })).toBeTruthy();
            expect(screen.getByRole("region", { name: group.title, hidden: true })).toBeTruthy();
        }
        showConfigKeys();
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
        openTab("Coming soon");
        expect(screen.getByRole("region", { name: "Coming soon" }).textContent).toContain(
            "Coming in v0.3",
        );
        // User copy, not developer notes: no ticket or ADR ids, no schema talk.
        const protection = screen.getByRole("region", { name: "Coming soon" }).textContent ?? "";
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
        // Hidden by default (T-287): no key chips until the switch is on.
        expect(container.querySelectorAll(".ah-setting-value code")).toHaveLength(0);
        showConfigKeys();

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
        expect(toggle.getAttribute("role")).toBe("switch");
        expect(toggle.getAttribute("aria-checked")).toBe("false");

        fireEvent.click(toggle);
        await waitFor(() => expect(backend.set).toHaveBeenCalledWith("app.autostart", true));
        await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
        showConfigKeys();
        expect(text()).toContain("app.autostart = true");
        expect(text()).toContain("source: file");
    });

    it("settings_shows_where_an_override_came_from", async () => {
        render(<Settings backend={fakeBackend()} />);
        await screen.findByLabelText("Tray resident");
        showConfigKeys();
        // §3.1 rule 1: an env/policy override is visible on the control it overrides.
        expect(text()).toContain("source: env");
        expect(text()).toContain("source: policy");
        expect(text()).toContain("source: file");
    });

    it("settings_rejects_a_bad_digest_without_writing", async () => {
        const backend = fakeBackend();
        render(<Settings backend={backend} />);
        const digest = await screen.findByLabelText("Digest window");
        openTab("Alerts");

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
        await screen.findByLabelText("Start at login");
        openTab("Data & privacy");
        const danger = screen.getByRole("region", { name: "Danger zone" });
        expect(danger.textContent).toContain("Delete all data");
        const button = screen.getByRole("button", { name: "Delete everything" });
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
        await screen.findByLabelText("Start at login");
        openTab("Alerts");
        // The form opens inline from the list's last row.
        fireEvent.click(screen.getByRole("button", { name: "Add channel…" }));
        const platform = screen.getByLabelText("channel platform");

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
        openTab("Detection");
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
        openTab("Detection");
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

        await screen.findByLabelText("Start at login");
        openTab("Alerts");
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

describe("settings save feedback (T-290)", () => {
    it("settings_saved_a_change_says_saved_in_its_row", async () => {
        const backend = fakeBackend();
        const { container } = render(<Settings backend={backend} />);
        await screen.findByLabelText("Start at login");
        const select = container.querySelector('[data-key="app.theme"] select') as HTMLSelectElement;
        fireEvent.change(select, { target: { value: "light" } });
        await waitFor(() => expect(backend.set).toHaveBeenCalledWith("app.theme", "light"));
        const status = await waitFor(() => {
            const node = container.querySelector('[data-key="app.theme"] .ah-setting-saved') as HTMLElement;
            expect(node.textContent).toContain("Saved");
            return node;
        });
        expect(status.getAttribute("role")).toBe("status");
    });

    it("settings_saved_a_refused_change_says_not_saved_and_never_saved", async () => {
        const backend = fakeBackend({
            set: vi.fn(async () => {
                throw new Error("daemon refused the value");
            }),
        });
        const { container } = render(<Settings backend={backend} />);
        await screen.findByLabelText("Start at login");
        const select = container.querySelector('[data-key="app.theme"] select') as HTMLSelectElement;
        fireEvent.change(select, { target: { value: "light" } });
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toContain("Not saved:");
        expect(alert.textContent).toContain("daemon refused the value");
        expect(container.querySelector('[data-key="app.theme"] .ah-setting-saved')!.textContent).toBe("");
    });
});

/** §8: ending the daemon is a two-step action, and the window hears that it happened. */
describe("daemon lifecycle", () => {
    it("stops the daemon on the second click and announces it", async () => {
        const stop = vi.fn(async () => {});
        const heard = vi.fn();
        window.addEventListener(DAEMON_STOPPED_EVENT, heard);
        render(<Settings backend={fakeBackend()} stopDaemon={stop} />);
        await screen.findByRole("tab", { name: "Monitoring" });
        openTab("Monitoring");
        const control = screen.getByTestId("stop-daemon");
        const button = within(control).getByRole("button");
        fireEvent.click(button);
        expect(stop, "the first click only arms the action").not.toHaveBeenCalled();
        fireEvent.click(button);
        await waitFor(() => expect(stop).toHaveBeenCalledTimes(1));
        await waitFor(() => expect(heard).toHaveBeenCalledTimes(1));
        expect(within(control).getByRole("status")).toBeTruthy();
        window.removeEventListener(DAEMON_STOPPED_EVENT, heard);
    });
});
