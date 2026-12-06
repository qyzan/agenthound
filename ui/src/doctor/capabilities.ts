// The Doctor's capability matrix (`docs/desktop.md` §2.5, ARCHITECTURE §14): what each sensor can
// see on this platform, what it cannot, why, and the one command or setting that would upgrade it.
//
// The matrix is static — it is what the *build* can do. The daemon reports which fidelity this
// machine actually reached (`DoctorReport`), and the two are joined here. A row is never upgraded
// on a guess: a capability the report does not mention stays `unavailable`.

import { t } from "../i18n/en";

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
    /** `full`, `medium` or `none`; a row may also say `partial`, and the profile row names the
     * profile (`quiet`, `balanced`, `strict`) — `buildMatrix` reads all of them. */
    fidelity: Fidelity | string;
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
        capability: t("doctor.process_tree_and_lineage"),
        mechanism: t("doctor.procfs_netlink_connector"),
        sees: t("doctor.every_process_start_its_parent_chain_and_exec_events"),
        misses: t("doctor.nothing_on_this_stack_a_short_lived_process_below_the_1_s_poll_can_be_at"),
        upgrade: {
            kind: "setting",
            value: "sensors.high_fidelity = true",
            why: "The connector catches exec events the polling interval would otherwise miss.",
        },
    },
    {
        id: "file-access",
        sensor: "sensor-file",
        capability: t("doctor.file_reads_and_writes"),
        mechanism: t("doctor.inotify_fanotify_needs_root"),
        sees: t("doctor.config_and_secret_scope_paths_to_depth_6_with_a_200_ms_debounce"),
        misses: t("doctor.a_read_that_never_touches_the_filesystem_metadata_and_paths_deeper_than"),
        upgrade: {
            kind: "setting",
            value: "scope.extra += <path>",
            why: "Deeper paths are not followed; list them explicitly instead of widening depth.",
        },
    },
    {
        id: "per-pid-sockets",
        sensor: "sensor-net",
        capability: t("doctor.per_pid_sockets_and_byte_counts"),
        mechanism: t("doctor.proc_net_socket_inodes"),
        sees: t("doctor.which_pid_owns_a_socket_the_destination_and_bytes_out_sampled_every_250"),
        misses: t("doctor.per_connection_payload_and_hosts_resolved_outside_the_sample_domain_is_t"),
        upgrade: {
            kind: "setting",
            value: "detect.preset = strict",
            why: "Keeps low-confidence episodes instead of folding them into the digest.",
        },
    },
    {
        id: "passive-sni",
        sensor: "sensor-net",
        capability: t("doctor.passive_sni_without_a_proxy"),
        mechanism: t("doctor.ebpf_opt_in"),
        sees: t("doctor.tls_sni_names_for_every_connection_including_ones_that_never_hit_dns_in"),
        misses: t("doctor.everything_until_the_ebpf_helper_is_installed_the_unprivileged_default_h"),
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
        capability: t("doctor.full_fidelity_profile"),
        mechanism: t("doctor.ebpf_aya"),
        sees: t("doctor.exec_connect_and_write_events_as_they_happen_without_a_polling_gap"),
        misses: t("doctor.nothing_that_happens_in_user_space_but_kernel_modules_or_a_hostile_root"),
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
        capability: t("doctor.always_on_monitoring"),
        mechanism: t("doctor.polling_unprivileged"),
        sees: t("doctor.everything_the_unprivileged_sensors_cover_from_login_to_logout"),
        misses: t("doctor.nothing_while_the_daemon_runs_if_it_is_stopped_the_timeline_shows_a_gap"),
        upgrade: {
            kind: "command",
            value: "agenthound up",
            why: "Starts the daemon for this session, so the sensors above are actually attached.",
        },
    },
    // The rows below are the ones the daemon added after the first matrix (T-204, T-229, T-230,
    // T-232): the window must know them or it would call its own daemon's report unknown.
    {
        id: "privileged-sources",
        sensor: "daemon",
        capability: t("doctor.privileged_sources"),
        mechanism: t("doctor.privileged_sources_mechanism"),
        sees: t("doctor.privileged_sources_sees"),
        misses: t("doctor.privileged_sources_misses"),
    },
    {
        id: "scope",
        sensor: "daemon",
        capability: t("doctor.watched_paths"),
        mechanism: t("doctor.watched_paths_mechanism"),
        sees: t("doctor.watched_paths_sees"),
        misses: t("doctor.watched_paths_misses"),
        upgrade: {
            kind: "setting",
            value: "scope.projects",
            why: t("doctor.watched_paths_fix"),
        },
    },
    {
        id: "profile",
        sensor: "daemon",
        capability: t("doctor.sensitivity_profile"),
        mechanism: t("doctor.sensitivity_profile_mechanism"),
        sees: t("doctor.sensitivity_profile_sees"),
        misses: t("doctor.sensitivity_profile_misses"),
        upgrade: {
            kind: "setting",
            value: "detect.preset = strict",
            why: t("doctor.sensitivity_profile_fix"),
        },
    },
    {
        id: "rules-bundle",
        sensor: "daemon",
        capability: t("doctor.detection_rules"),
        mechanism: t("doctor.detection_rules_mechanism"),
        sees: t("doctor.detection_rules_sees"),
        misses: t("doctor.detection_rules_misses"),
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

/** What the daemon's `fidelity` word means for the matrix. `partial` is a row that works with a
 * named exception; the profile row's word is the profile itself, a choice and not a degradation.
 * Anything unrecognised is `medium`: never full, never claimed missing. */
function readFidelity(id: string, word: string): Fidelity {
    if (word === "full" || word === "none") return word;
    if (word === "medium" || word === "partial") return "medium";
    return id === "profile" ? "full" : "medium";
}

export function buildMatrix(report: DoctorReport): DoctorMatrix {
    const byId = new Map(report.capabilities.map(state => [state.id, state]));
    const rows = CAPABILITIES.map(capability => {
        const state = byId.get(capability.id);
        return {
            capability,
            // No observation means no claim: an unmentioned row is unavailable, not assumed full.
            fidelity: state ? readFidelity(capability.id, String(state.fidelity)) : ("none" as Fidelity),
            reason: state?.reason ?? "the daemon did not report this capability",
        };
    });
    const known = new Set(CAPABILITIES.map(capability => capability.id));
    return { rows, unknown: report.capabilities.filter(state => !known.has(state.id)) };
}

export function describeRow(row: DoctorRow): string {
    return `${row.capability.sensor}: ${FIDELITY_LABEL[row.fidelity]}`;
}
