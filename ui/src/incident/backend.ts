// The screens' door to the daemon: `timeline.query`, `incident.get`, `incident.ack`,
// `incident.snooze`, `export.bundle` (`docs/desktop.md` §5). The default implementation is the
// real socket; a test supplies its own.

import { daemonRequest } from "../ipc_client";
import type { AllowEntry, Incident, TimelineEntry } from "./types";

export interface ExportOptions {
    /** Paths and hosts are optional in the bundle (§2.4 Export). */
    include_paths: boolean;
}

export interface IncidentBackend {
    timelineQuery(): Promise<TimelineEntry[]>;
    incidentGet(id: string): Promise<Incident>;
    ack(id: string): Promise<void>;
    snooze(id: string, minutes: number): Promise<void>;
    exportBundle(id: string, options: ExportOptions): Promise<{ path: string }>;
    /** §6.1: allow a destination or a path, with the reason the daemon requires (T-220). */
    allow(kind: "destination" | "path", value: string, reason: string): Promise<AllowEntry>;
}

export const ipcIncident: IncidentBackend = {
    async timelineQuery() {
        return await daemonRequest<TimelineEntry[]>("timeline.query");
    },
    async incidentGet(id) {
        return await daemonRequest<Incident>("incident.get", { id });
    },
    async ack(id) {
        await daemonRequest("incident.ack", { id });
    },
    async snooze(id, minutes) {
        await daemonRequest("incident.snooze", { id, minutes });
    },
    async exportBundle(id, options) {
        return await daemonRequest<{ path: string }>("export.bundle", {
            id,
            include_paths: options.include_paths,
        });
    },
    async allow(kind, value, reason) {
        const answer = await daemonRequest<{ entry: AllowEntry }>("allowlist.add", {
            kind,
            value,
            reason,
        });
        return answer.entry;
    },
};
