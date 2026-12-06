// `agents.list` of `docs/desktop.md` §5: the inventory rows the CLI's `agenthound agents` prints,
// as the table wants them, and `sessions.list` (ADR-0012 §2): which of those are running, and
// whether agenthound started them.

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

/**
 * One running session (ADR-0012 §2): `proxied` when `agenthound run` launched it, `direct` when a
 * sensor found it. The two sources are one list, so the screen never guesses.
 */
export interface SessionRow {
    id: string;
    pid: number;
    family: string;
    /** The binary the wrapper launched; null for a session only a sensor saw. */
    argv0: string | null;
    started_at: number;
    mode: "proxied" | "direct";
    source: "wrapper" | "sensor";
}

export interface AgentsBackend {
    list(): Promise<AgentRow[]>;
    /** Optional: a backend that cannot see the daemon has no session list to show. */
    sessions?(): Promise<SessionRow[]>;
}

export const ipcAgents: AgentsBackend = {
    async list() {
        return await daemonRequest<AgentRow[]>("agents.list");
    },
    async sessions() {
        return await daemonRequest<SessionRow[]>("sessions.list");
    },
};
