// `events.subscribe` (`docs/desktop.md` §5): one coalesced batch per call, and the window keeps
// exactly one call in flight while it is visible. A hidden window drops the subscription because
// its webview is destroyed (§7, `tray/lifecycle.ts`) — there is nothing to keep current.
//
// In a plain browser there is no daemon to subscribe to; `daemonRequest` throws, which the window
// renders as stale rather than as a quiet daemon.

import { daemonRequest } from "../ipc_client";

export interface StreamBatch {
    events: unknown[];
    /** Events the daemon dropped because this subscriber fell behind (§6.8) — visible, not silent. */
    dropped: number;
}

export interface EventStream {
    subscribe(): Promise<StreamBatch>;
}

export const ipcEvents: EventStream = {
    async subscribe() {
        const answer = await daemonRequest<{
            subscribed: boolean;
            events: unknown[];
            dropped: number;
        }>("events.subscribe");
        return { events: answer.events ?? [], dropped: answer.dropped ?? 0 };
    },
};
