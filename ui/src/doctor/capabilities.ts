// The Doctor's capability matrix (`docs/desktop.md` §2.5, ARCHITECTURE §14): what each sensor can
// see on this platform, what it cannot, why, and the one command or setting that would upgrade it.
//
// The matrix is static — it is what the *build* can do. The daemon reports which fidelity this
// machine actually reached (`DoctorReport`), and the two are joined here. A row is never upgraded
// on a guess: a capability the report does not mention stays `unavailable`.

export type Fidelity = "full" | "medium" | "none";

export interface Upgrade {
    kind: "command" | "setting";
    value: string;
    /** Why this fixes the row, one line. */
    why: string;
    needs_root?: boolean;
}

export interface CapabilityRow {
    id: string;
    sensor: string;
    capability: string;
    /** The mechanism on Linux, from ARCHITECTURE §14. */
    mechanism: string;
    sees: string;
    misses: string;
    upgrade?: Upgrade;
}

export interface CapabilityState {
    id: string;
    fidelity: Fidelity;
    /** The daemon's own words for why it landed here. */
    reason?: string;
}

export interface DegradedState {
    id: string;
    title: string;
    detail: string;
    /** The screen's consequence, straight from §8. */
    consequence: string;
    fix?: Upgrade;
}

export interface DoctorReport {
    capabilities: CapabilityState[];
    degraded: DegradedState[];
}

export const CAPABILITIES: CapabilityRow[] = [
    {
        id: "process-tree",
        sensor: "sensor-process",
        capability: "Process tree and lineage",
        mechanism: "procfs + netlink connector",
        sees: "Every process start, its parent chain and exec events.",
        misses: "Nothing on this stack; a short-lived process below the 1 s poll can be attributed late.",
        upgrade: {
            kind: "setting",
            value: "sensors.high_fidelity = true",
            why: "The connector catches exec events the polling interval would otherwise miss.",
        },
    },
    {
        id: "file-access",
        sensor: "sensor-file",
        capability: "File reads and writes",
        mechanism: "inotify (fanotify needs root)",
        sees: "Config and secret-scope paths to depth 6, with a 200 ms debounce.",
        misses: "A read that never touches the filesystem metadata, and paths deeper than depth 6.",
        upgrade: {
            kind: "setting",
            value: "scope.extra += <path>",
            why: "Deeper paths are not followed; list them explicitly instead of widening depth.",
        },
    },
    {
        id: "per-pid-sockets",
        sensor: "sensor-net",
        capability: "Per-PID sockets and byte counts",
        mechanism: "/proc/net/* + socket inodes",
        sees: "Which PID owns a socket, the destination and bytes out, sampled every 250 ms.",
        misses: "Per-connection payload and hosts resolved outside the sample; domain is the SNI or DNS answer seen.",
        upgrade: {
            kind: "setting",
            value: "detect.preset = strict",
            why: "Keeps low-confidence episodes instead of folding them into the digest.",
        },
    },
    {
        id: "passive-sni",
        sensor: "sensor-net",
        capability: "Passive SNI without a proxy",
        mechanism: "eBPF (opt-in)",
        sees: "TLS SNI names for every connection, including ones that never hit DNS in-window.",
        misses: "Everything, until the eBPF helper is installed — the unprivileged default has no SNI.",
        upgrade: {
            kind: "command",
            value: "agenthound sensors enable --high-fidelity",
            why: "Installs and starts the eBPF helper as a separate optional process.",
            needs_root: true,
        },
    },
    {
        id: "full-fidelity",
        sensor: "sensor-process / sensor-net",
        capability: "Full fidelity profile",
        mechanism: "eBPF/aya",
        sees: "Exec, connect and write events as they happen, without a polling gap.",
        misses: "Nothing that happens in user space, but kernel modules or a hostile root stay outside.",
        upgrade: {
            kind: "command",
            value: "agenthound sensors enable --high-fidelity",
            why: "The same helper that gives SNI also removes the polling gap.",
            needs_root: true,
        },
    },
    {
        id: "default-mode",
        sensor: "daemon",
        capability: "Always-on monitoring",
        mechanism: "polling, unprivileged",
        sees: "Everything the unprivileged sensors cover, from login to logout.",
        misses: "Nothing while the daemon runs; if it is stopped, the timeline shows a gap, not silence.",
        upgrade: {
            kind: "command",
            value: "agenthound up",
            why: "Starts the daemon for this session, so the sensors above are actually attached.",
        },
    },
];

/** `sensor-net: medium fidelity, polling` is the sentence a support conversation quotes. */
export const FIDELITY_LABEL: Record<Fidelity, string> = {
    full: "full fidelity",
    medium: "medium fidelity, polling",
    none: "unavailable",
};

/** Exit-code equivalents, so the screen and `agenthound doctor` say the same thing. */
export const FIDELITY_EXIT: Record<Fidelity, 0 | 3> = {
    full: 0,
    medium: 3,
    none: 3,
};

export interface DoctorRow {
    capability: CapabilityRow;
    fidelity: Fidelity;
    reason?: string;
}

export interface DoctorMatrix {
    rows: DoctorRow[];
    /** Capabilities the daemon reported that this build does not know about. */
    unknown: CapabilityState[];
}

export function buildMatrix(report: DoctorReport): DoctorMatrix {
    const byId = new Map(report.capabilities.map(state => [state.id, state]));
    const rows = CAPABILITIES.map(capability => {
        const state = byId.get(capability.id);
        return {
            capability,
            // No observation means no claim: an unmentioned row is unavailable, not assumed full.
            fidelity: state?.fidelity ?? ("none" as Fidelity),
            reason: state?.reason ?? "the daemon did not report this capability",
        };
    });
    const known = new Set(CAPABILITIES.map(capability => capability.id));
    return { rows, unknown: report.capabilities.filter(state => !known.has(state.id)) };
}

export function describeRow(row: DoctorRow): string {
    return `${row.capability.sensor}: ${FIDELITY_LABEL[row.fidelity]}`;
}
