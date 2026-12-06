// The settings window's door to the daemon: the three methods of `docs/desktop.md` §5 it needs,
// plus the two actions §3 lists as actions rather than keys. The default implementation is the
// real socket; a test supplies its own.

import { applyAutostart, daemonRequest, openConfigFile } from "../ipc_client";
import type { Source } from "./schema";

export interface SettingsSnapshot {
    /** Effective value per backing key (§3.1 rule 1). */
    values: Record<string, unknown>;
    /** Where each effective value came from: default, file, env, policy. */
    sources: Record<string, Source>;
}

export interface SinkTestResult {
    ok: boolean;
    /** HTTP status when the channel failed; the spec shows it once. */
    status?: number;
    error?: string;
}

export interface SnoozeView {
    id: string;
    /** `rule` or `project`. */
    scope: string;
    /** The rule id, or the project root. */
    value: string;
    reason: string;
    /** The unix second the mute lapses; nothing mutes for good (§6). */
    until: number;
}

export interface SettingsBackend {
    load(): Promise<SettingsSnapshot>;
    /** `settings.set` — the daemon validates with the same schema it loads. */
    set(path: string, value: unknown): Promise<void>;
    /** `storage.reset`, behind a typed confirmation. */
    reset(): Promise<void>;
    /** `sinks.test` for one channel. */
    testSink(index: number): Promise<SinkTestResult>;
    /**
     * *Open in editor* for `app.config_path` (`ARCHITECTURE.md` §11.4): the shell opens the file,
     * so no daemon method is involved — `config.open` does not exist and is never sent.
     */
    openConfig(path: string): Promise<void>;
    /** `snooze.list` — §6's rule and project mutes that are still running (T-222). */
    snoozes(): Promise<SnoozeView[]>;
}

export const ipcSettings: SettingsBackend = {
    async load() {
        return await daemonRequest<SettingsSnapshot>("settings.get");
    },
    async set(path, value) {
        await daemonRequest("settings.set", { path, value });
        // T-235: the login entry lives in the session's config home, not the daemon's store, so
        // the key that names it is applied by the shell once the daemon has accepted the value.
        if (path === "app.autostart") {
            await applyAutostart(value === true);
        }
    },
    async reset() {
        await daemonRequest("settings.reset");
    },
    async testSink(index) {
        return await daemonRequest<SinkTestResult>("sinks.test", { index });
    },
    async openConfig(path) {
        await openConfigFile(path);
    },
    async snoozes() {
        const answer = await daemonRequest<{ entries: SnoozeView[] }>("snooze.list");
        return answer.entries;
    },
};

/** T-290: fired on `window` with the key as `detail` after a setting was written. */
export const SETTING_SAVED_EVENT = "agenthound:setting-saved";

/** Fired on `window` once `daemon.stop` was accepted, so the shell re-reads `status.get`. */
export const DAEMON_STOPPED_EVENT = "agenthound:daemon-stopped";
