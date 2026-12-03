// The screens' door to the daemon: `timeline.query`, `incident.get`, `incident.ack`,
// `incident.snooze`, `export.bundle` (`docs/desktop.md` §5). The default implementation is the
// real socket; a test supplies its own.

import { daemonRequest } from "../ipc_client";
import type { Incident, TimelineEntry } from "./types";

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
}

export const ipcIncident: IncidentBackend = {
    async timelineQuery() {
        return await daemonRequest<TimelineEntry[]>("timeline.query");
    },
    async incidentGet() {
        return await daemonRequest<Incident>("incident.get");
    },
    async ack() {
        await daemonRequest("incident.ack");
    },
    async snooze() {
        await daemonRequest("incident.snooze");
    },
    async exportBundle() {
        return await daemonRequest<{ path: string }>("export.bundle");
    },
};
