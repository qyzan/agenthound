// The shell's only door to the daemon: two Tauri commands, both of which speak the
// daemon's own socket protocol (`ui/src/main.rs`, `docs/desktop.md` §5).
//
// There is no mock here. When the shell is not running, or the daemon is not running, the
// result is `degraded` with the reason — a security UI must never invent a clean verdict.

import { invoke } from "@tauri-apps/api/core";
import type { DaemonState } from "./types.generated";

export type { DaemonState } from "./types.generated";

/** Whether this page runs inside the Tauri shell rather than a plain browser. */
export function inShell(): boolean {
    return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

/** `status.get`, as the window renders it. */
export async function daemonStatus(): Promise<DaemonState> {
    if (!inShell()) {
        return { state: "degraded", reason: "not running inside the agenthound shell" };
    }
    try {
        return await invoke<DaemonState>("daemon_status");
    } catch (error) {
        return { state: "degraded", reason: String(error) };
    }
}

/**
 * The shell command that runs `agenthoundd` when it is not there and waits for its socket
 * (`docs/desktop.md` §8, *Start monitoring*). The result is the daemon's answer, never an
 * optimistic "started": a spawn that produced no socket stays degraded with its reason.
 */
export async function startMonitoring(): Promise<DaemonState> {
    if (!inShell()) {
        return { state: "degraded", reason: "not running inside the agenthound shell" };
    }
    try {
        return await invoke<DaemonState>("start_monitoring");
    } catch (error) {
        return { state: "degraded", reason: String(error) };
    }
}

/**
 * `daemon.stop` (`docs/desktop.md` §5): *Hentikan daemon*. The daemon leaves its loop and removes
 * its socket and token, the shutdown SIGTERM asks for; the window re-reads `status.get` afterwards
 * and shows §8's notice rather than stale live data.
 */
export async function stopDaemon(): Promise<void> {
    await daemonRequest("daemon.stop");
}

/**
 * `app.autostart` (`docs/desktop.md` §3): the shell writes or removes the session's login entry
 * (`$XDG_CONFIG_HOME/autostart/agenthound.desktop`), because only the shell knows which binary a
 * session should run. Outside the shell nothing is installed, like the tray.
 */
export async function applyAutostart(enabled: boolean): Promise<void> {
    if (!inShell()) return;
    await invoke("apply_autostart", { enabled });
}

/**
 * *Open in editor* (`docs/desktop.md` §3, `ARCHITECTURE.md` §11.4): the shell opens
 * `app.config_path` with the desktop's own handler. Never a daemon method — the daemon has no
 * window — and a plain browser has nothing to open with, so there it is a no-op like the tray.
 */
/**
 * §3's `app.locale`, read once at boot the same way `app.theme` is (`loadThemeChoice`): the window
 * needs it before the first frame is drawn, and a daemon that does not answer leaves English.
 */
export async function loadLocaleChoice(): Promise<unknown> {
    const snapshot = await daemonRequest<{ values: Record<string, unknown> }>("settings.get");
    return snapshot.values?.["app.locale"];
}

export async function openConfigFile(path: string): Promise<void> {
    if (!inShell()) return;
    // An editor that fails to launch is the desktop's problem, not a reason to break the window.
    await invoke("open_config", { path }).catch(() => {});
}

/**
 * Any other method of the IPC surface, with its arguments. Throws with the daemon's own reason;
 * `args` is omitted from the wire when the method needs none, so the daemon sees the same
 * request the CLI builds.
 */
export async function daemonRequest<T>(method: string, args?: unknown): Promise<T> {
    if (!inShell()) {
        throw new Error("not running inside the agenthound shell");
    }
    return await invoke<T>("daemon_request", { method, args: args ?? null });
}
