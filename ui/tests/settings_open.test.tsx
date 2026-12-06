// T-196: *Open config file* opens `app.config_path` through the Tauri shell
// (`ARCHITECTURE.md` §11.4 "open in editor"), and the window never sends the daemon method
// `config.open`, which does not exist.

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { invoke, daemonRequest } = vi.hoisted(() => ({
    invoke: vi.fn(async (_command: string, _args?: unknown) => undefined),
    daemonRequest: vi.fn(async () => ({})),
}));

vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("../src/ipc_client", async importOriginal => {
    const actual = await importOriginal<typeof import("../src/ipc_client")>();
    return { ...actual, daemonRequest };
});

import { ipcSettings, type SettingsBackend, type SettingsSnapshot } from "../src/settings/backend";
import { Settings } from "../src/settings/Settings";

afterEach(() => {
    cleanup();
    delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    invoke.mockClear();
    daemonRequest.mockClear();
});

beforeEach(() => {
    // The shell the window runs in; a plain browser would have nothing to open with.
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
});

const CONFIG = "/home/dev/.config/agenthound/config.toml";

function snapshot(configPath: string | null): SettingsSnapshot {
    return {
        values: {
            "app.autostart": false,
            "app.theme": "system",
            "app.tray": true,
            "app.config_path": configPath,
            "alerts.no_egress": false,
        },
        sources: { "app.theme": "default" },
    };
}

/** The window's own backend, with the real *Open in editor* and a fake load. */
function backendFor(configPath: string | null): SettingsBackend {
    return {
        load: async () => snapshot(configPath),
        set: vi.fn(async () => {}),
        reset: vi.fn(async () => {}),
        testSink: vi.fn(async () => ({ ok: true })),
        openConfig: path => ipcSettings.openConfig(path),
        snoozes: vi.fn(async () => []),
    };
}

async function clickOpenInEditor() {
    fireEvent.click(await screen.findByRole("tab", { name: "Advanced" }));
    const button = await screen.findByRole("button", { name: "Open in editor" });
    fireEvent.click(button);
    return button;
}

describe("settings open in editor", () => {
    it("settings_open_config_hands_the_path_to_the_shell", async () => {
        render(<Settings backend={backendFor(CONFIG)} />);
        await clickOpenInEditor();

        await waitFor(() =>
            expect(invoke).toHaveBeenCalledWith("open_config", { path: CONFIG }),
        );
        // One command, the shell's, with the path the daemon reported.
        expect(invoke).toHaveBeenCalledTimes(1);
    });

    it("settings_open_config_never_sends_a_daemon_method", async () => {
        render(<Settings backend={backendFor(CONFIG)} />);
        await clickOpenInEditor();
        await waitFor(() => expect(invoke).toHaveBeenCalled());

        // The daemon has no `config.open`; nothing about opening the file goes over the socket.
        expect(daemonRequest).not.toHaveBeenCalledWith("config.open", expect.anything());
        expect(daemonRequest).not.toHaveBeenCalled();

        // With no path there is nothing to open: the button is disabled and nothing is invoked.
        cleanup();
        invoke.mockClear();
        render(<Settings backend={backendFor(null)} />);
        fireEvent.click(await screen.findByRole("tab", { name: "Advanced" }));
        const disabled = (await screen.findByRole("button", {
            name: "Open in editor",
        })) as HTMLButtonElement;
        expect(disabled.disabled).toBe(true);
        fireEvent.click(disabled);
        await new Promise(resolve => setTimeout(resolve, 10));
        expect(invoke).not.toHaveBeenCalled();
    });
});
