// What the wizard asks of the machine, named once so the window and the tests agree.
//
// The window's only door to the daemon is `ipc_client.ts`; these four calls are methods of the
// same socket surface (`docs/desktop.md` §5). A test supplies its own implementation instead of
// a socket; nothing here invents data when the call fails.

import { daemonRequest } from "../ipc_client";
import { t } from "../i18n/en";

export type ChannelType = "file" | "slack" | "telegram" | "webhook";

export interface ScanProgress {
    scanned: number;
    total: number;
}

export interface ScanSummary {
    agents: number;
    sensors: number;
    gaps: number;
}

export interface WizardBackend {
    /** `scan.start`: the COLD pass. Progress is optional — a daemon may answer once. */
    startScan(onProgress?: (progress: ScanProgress) => void): Promise<ScanSummary>;
    /** `scan.cancel`: stop the pass, keeping what it already found. */
    cancelScan(): Promise<void>;
    /**
     * `settings.set` for the chosen sink: the step collects the one field the channel needs
     * (path, webhook URL or bot token) and appends it to `alerts.sinks`.
     */
    saveChannel(channel: ChannelType, value: string, chatId?: string): Promise<void>;
    /** `sinks.test`: one synthetic alert to the channel `saveChannel` just wrote. */
    testChannel(channel: ChannelType): Promise<void>;
}

/** §3.2's four fields, in the order the settings schema names them. */
function sinkEntry(channel: ChannelType, value: string, chatId: string): Record<string, unknown> {
    switch (channel) {
        case "file":
            return { type: "file", path: value };
        case "slack":
            return { type: "slack", webhook: value };
        // Telegram needs two values, and the daemon refuses an empty chat id (T-149).
        case "telegram":
            return { type: "telegram", token: value, chat_id: chatId };
        case "webhook":
            return { type: "webhook", url: value };
    }
}

/** The channels the daemon currently holds; an unreadable value is an error, not an empty list. */
async function sinks(): Promise<Record<string, unknown>[]> {
    const snapshot = await daemonRequest<{ values: Record<string, unknown> }>("settings.get");
    const value = snapshot.values["alerts.sinks"];
    if (!Array.isArray(value)) {
        return [];
    }
    return value.map(entry =>
        typeof entry === "object" && entry !== null ? (entry as Record<string, unknown>) : {},
    );
}

export const ipcBackend: WizardBackend = {
    async startScan() {
        return await daemonRequest<ScanSummary>("scan.start");
    },
    async cancelScan() {
        await daemonRequest("scan.cancel");
    },
    async saveChannel(channel, value, chatId = "") {
        const trimmed = value.trim();
        if (trimmed === "") {
            throw new Error(t("wizard.this_channel_needs_a_value_before_it_can_be_saved"));
        }
        if (channel === "telegram" && chatId.trim() === "") {
            throw new Error(t("wizard.telegram_needs_a_chat_id_as_well_as_the_bot_token"));
        }
        const existing = await sinks();
        await daemonRequest("settings.set", {
            path: "alerts.sinks",
            value: [...existing, sinkEntry(channel, trimmed, chatId.trim())],
        });
    },
    async testChannel(channel) {
        const existing = await sinks();
        let index = -1;
        existing.forEach((sink, at) => {
            if (sink.type === channel) index = at;
        });
        if (index < 0) {
            throw new Error("save the channel before testing it");
        }
        await daemonRequest("sinks.test", { index });
    },
};
