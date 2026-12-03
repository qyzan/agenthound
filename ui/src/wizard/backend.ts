// What the wizard asks of the machine, named once so the window and the tests agree.
//
// The window's only door to the daemon is `ipc_client.ts`; these four calls are methods of the
// same socket surface (`docs/desktop.md` §5). A test supplies its own implementation instead of
// a socket; nothing here invents data when the call fails.

import { daemonRequest } from "../ipc_client";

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
    /** `settings.set` for the chosen sink. */
    saveChannel(channel: ChannelType): Promise<void>;
    /** `sinks.test`: one synthetic alert to the chosen sink. */
    testChannel(channel: ChannelType): Promise<void>;
}

export const ipcBackend: WizardBackend = {
    async startScan() {
        return await daemonRequest<ScanSummary>("scan.start");
    },
    async cancelScan() {
        await daemonRequest("scan.cancel");
    },
    async saveChannel() {
        await daemonRequest("settings.set");
    },
    async testChannel() {
        await daemonRequest("sinks.test");
    },
};
