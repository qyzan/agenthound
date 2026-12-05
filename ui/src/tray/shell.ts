// The tray's door to the native shell (`ui/src/main.rs`). The behaviour is `tray/model.ts`; this
// file only carries it across. In a plain browser every call is a no-op, the same way the deep
// links and `daemonRequest` behave.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import { inShell } from "../ipc_client";
import type { TrayTone } from "./model";

/** The shell's `agenthound://tray` event: a menu id, forwarded unchanged. */
export function subscribeTrayMenus(handler: (menuId: string) => void): () => void {
    if (!inShell()) return () => {};
    const pending = listen<string>("agenthound://tray", event => handler(event.payload));
    return () => {
        pending.then(unlisten => unlisten()).catch(() => {});
    };
}

/** *Open*: the window comes forward; it is the same window the single-instance lock reuses. */
export async function focusWindow(): Promise<void> {
    if (!inShell()) return;
    await invoke("focus_window").catch(() => {});
}

/** *Quit*: the app exits. Never the daemon — that is `agenthoundd`'s separate process. */
export async function quitApp(): Promise<void> {
    if (!inShell()) return;
    await invoke("quit_app").catch(() => {});
}

export interface ShellTrayState {
    tone: TrayTone;
    badge: number;
    tooltip: string;
}

/** The icon's tone and the tooltip's badge, both computed by `tray/model.ts`. */
export async function setTrayState(state: ShellTrayState): Promise<void> {
    if (!inShell()) return;
    // A shell that cannot recolour its icon is a cosmetic loss, not a reason to break the window.
    await invoke("set_tray_state", {
        tone: state.tone,
        badge: state.badge,
        tooltip: state.tooltip,
    }).catch(() => {});
}
