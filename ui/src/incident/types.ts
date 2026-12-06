// The shapes the Timeline and Incident screens read (`docs/desktop.md` §2.3–2.4).
//
// Everything here is metadata: an episode names what was read by class, label and digest prefix,
// and where it went by domain and byte count. File contents and command lines never appear
// (§2.3), which is why no field can hold them.

export interface FiveLines {
    what_happened: string;
    who: string;
    where: string;
    why: string;
    do_next: string;
}

export interface EvidenceItem {
    /** `ev_…`, the id an alert references; the record travels, the evidence stays. */
    id: string;
    description: string;
    metadata: Record<string, string>;
}

export interface Episode {
    id: string;
    /** Local time, `HH:MM`. */
    at: string;
    /** RFC 3339 of the first evidence event: the window formats it in the user's zone (T-179). */
    ts?: string;
    /** The rule's title: what happened (T-179). */
    title?: string;
    /** The incident's subject, `~/…` folded (`~/.claude/settings.json`), or `null` (T-179). */
    subject?: string | null;
    /**
     * The one config leaf the row changed, `null` for a row that changed none (T-189): the
     * expanded row shows it instead of the read → socket → destination join.
     */
    change?: { key: string; changed?: boolean; old?: string; new?: string } | null;
    agent: string;
    read: { class: string; label: string; digest: string };
    destination: { domain: string; bytes_out: number };
    tier: string;
    /** The incident's own severity word (`docs/alerting.md` §4), or `null` when none was stored. */
    severity?: string | null;
    /** The daemon's open flag: not acknowledged, not inside a snooze window (§4, T-178). */
    open?: boolean;
    score: number;
    /** The read → socket → destination join, as evidence ids. */
    join: { read: string; socket: string; destination: string };
    incident_id?: string;
}

export interface GapMarker {
    /** When the blind spot started. */
    at: string;
    duration: string;
    reason: string;
}

export type TimelineEntry =
    | { kind: "episode"; episode: Episode }
    | { kind: "gap"; gap: GapMarker };

export type RemediationAction =
    | "rotate"
    | "remove-config"
    | "uninstall"
    | "open-file"
    | "restore-config";

export interface RemediationStep {
    action: RemediationAction;
    /** What the step does, one line. */
    label: string;
    /** The key label, config path or install path it acts on. */
    target: string;
    /** A command the user can copy and run; nothing here runs on its own. */
    command?: string;
}

export interface Incident {
    id: string;
    rule: string;
    tier: string;
    /** The incident's own severity word, or `null` when none was stored (T-178). */
    severity?: string | null;
    score: number;
    /** The contribution that crossed the tier's threshold, and the threshold itself. */
    threshold: number;
    five_lines: FiveLines;
    evidence: EvidenceItem[];
    remediation: RemediationStep[];
    /** T-264: where the cited rows sent data, `-` and 0 when no cited row was an egress. */
    destination?: { domain: string; bytes_out: number };
    /**
     * T-264: a cited row changed a configuration file, so the "did you change this yourself"
     * line applies. An exfil or a stranger's read does not.
     */
    config_change?: boolean;
    /** Unix seconds the snooze ends; the panel disables the reminder until then (T-181). */
    snoozed_until?: number | null;
    acknowledged: boolean;
    /** §6.1: the allowlist stopped this finding; it is kept as evidence, not delivered (T-220). */
    allowlisted?: boolean;
}

/** §6.1's allowlist entry, as `allowlist.list` answers it. */
export interface AllowEntry {
    id: string;
    kind: "destination" | "path";
    value: string;
    reason: string;
    who: string;
    created_ts: string;
}
