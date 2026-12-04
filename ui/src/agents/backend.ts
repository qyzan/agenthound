// `agents.list` of `docs/desktop.md` §5: the inventory rows the CLI's `agenthound agents` prints,
// as the table wants them. The daemon has no such method yet, so the screen renders its refusal.

import { daemonRequest } from "../ipc_client";

export interface AgentRow {
    family: string;
    /** Config directory or binary path, whichever the row is about. */
    path: string;
    version: string | null;
    /** Set when the install can execute commands and hold a key without being on the allowlist. */
    shadow: boolean;
    /** npm, brew, vendor script, system — as the scanner found it. */
    channel?: string;
}

export interface AgentsBackend {
    list(): Promise<AgentRow[]>;
}

export const ipcAgents: AgentsBackend = {
    async list() {
        return await daemonRequest<AgentRow[]>("agents.list");
    },
};
