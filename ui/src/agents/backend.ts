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
    /** T-282: the family has a live session root (wrapper or sensor). Absent on an older daemon. */
    running?: boolean;
    /** T-282: the pids of those session roots. */
    pids?: number[];
}

/** One agent family with every install the scanner found for it (T-283): `agents.list` has one row
 * per install, the screens show one entry per family. */
export interface FamilyGroup {
    family: string;
    installs: AgentRow[];
    /** The first version any install reported; null when none did. */
    version: string | null;
    /** `undefined` when no row said either way: the screen shows nothing rather than a guess. */
    running: boolean | undefined;
    pids: number[];
    shadow: boolean;
}

/** Rows folded by family, in family order; an install without a family keeps its own entry. */
export function groupByFamily(rows: AgentRow[]): FamilyGroup[] {
    const groups = new Map<string, FamilyGroup>();
    for (const row of rows) {
        const key = row.family || `?${row.path}`;
        let group = groups.get(key);
        if (!group) {
            group = {
                family: row.family,
                installs: [],
                version: null,
                running: undefined,
                pids: [],
                shadow: false,
            };
            groups.set(key, group);
        }
        group.installs.push(row);
        group.version = group.version ?? row.version;
        if (row.running !== undefined) group.running = (group.running ?? false) || row.running;
        for (const pid of row.pids ?? []) if (!group.pids.includes(pid)) group.pids.push(pid);
        group.shadow = group.shadow || row.shadow;
    }
    return [...groups.values()].sort((a, b) => a.family.localeCompare(b.family));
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
    /** T-282: the agent's own helper processes folded into this root; absent for a wrapper row. */
    children?: number;
    /** T-287: the first few arguments of the process (paths shortened, no `=` values). */
    cmdline?: string[];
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
