// Every control of `docs/desktop.md` §3, one entry per backing key, in the order the spec lists
// them. The window renders this table; a key that is missing here cannot be reached from the app,
// so the "every key" promise is a list that a test can walk.
//
// `unavailable` marks a control the build cannot back yet (§3.1 rule 5: privilege and v0.3 work
// are shown, not silently requested). It is shown with its reason, never as a working toggle.
//
// The tables are rebuilt when `app.locale` changes: a label read through `t()` at import time
// would stay in the language the module was first imported with (T-2xx).

import { AGENT_FAMILIES, type AgentFamily } from "./families";
import { subscribeLocale, t } from "../i18n/en";

export type Source = "default" | "file" | "env" | "policy";

export type GroupId =
    | "general"
    | "monitoring"
    | "fidelity"
    | "alerts"
    | "data"
    | "advanced"
    | "protection";

export interface Group {
    id: GroupId;
    title: string;
}

export type ControlKind =
    | "toggle"
    | "select"
    | "text"
    | "duration"
    | "window"
    | "paths"
    | "list"
    | "retention"
    | "channels"
    | "canaries"
    | "open-config"
    | "reset"
    | "status";

export interface Option {
    value: string;
    label: string;
}

export interface Control {
    /** The backing key, exactly as §3 prints it. */
    key: string;
    label: string;
    group: GroupId;
    kind: ControlKind;
    /** §3.1 rule 2: one line saying what the value does. */
    consequence: string;
    options?: Option[];
    /** A `list` control's seeded pickers (T-140): the value written is the family id only. */
    families?: AgentFamily[];
    placeholder?: string;
    /** Why the control cannot be used in this build. */
    unavailable?: string;
}

function groupTable(): Group[] {
    return [
        { id: "general", title: t("settings.general") },
        { id: "monitoring", title: t("settings.monitoring") },
        { id: "fidelity", title: t("settings.fidelity") },
        { id: "alerts", title: t("settings.alerts") },
        { id: "data", title: t("settings.data") },
        { id: "advanced", title: t("settings.advanced") },
        { id: "protection", title: t("settings.protection_v0_3") },
    ];
}

/// Retention classes, with the days the store uses when the map has no entry for them
/// (`crates/core/src/store/mod.rs` `RetentionClass::days`).
function retentionTable(): { key: string; label: string; days: number }[] {
    return [
        { key: "incident", label: t("settings.incidents_and_tamper_evidence"), days: 90 },
        { key: "d1d2", label: t("settings.d1_d2_evidence"), days: 30 },
        { key: "d3d4", label: t("settings.d3_d4_debugging_data"), days: 7 },
        { key: "raw_file_read", label: t("settings.bulk_raw_file_reads"), days: 1 },
    ];
}

function channelPlatformTable(): Option[] {
    return [
        { value: "file", label: t("settings.file_local_jsonl") },
        { value: "slack", label: t("wizard.slack_webhook") },
        { value: "telegram", label: t("wizard.telegram_bot") },
        { value: "webhook", label: t("wizard.generic_webhook") },
    ];
}

function severityTable(): Option[] {
    return [
        { value: "low", label: t("settings.low_and_up") },
        { value: "medium", label: t("settings.medium_and_up") },
        { value: "high", label: t("settings.high_and_up") },
        { value: "critical", label: t("settings.critical_only") },
    ];
}

function privacyLevelTable(): Option[] {
    return [
        { value: "minimal", label: t("settings.minimal") },
        { value: "standard", label: t("settings.standard") },
        { value: "verbose", label: t("settings.verbose") },
    ];
}

function controlTable(): Control[] {
    return [
        {
            key: "app.autostart",
            label: t("settings.start_at_login"),
            group: "general",
            kind: "toggle",
            consequence: t("settings.adds_a_per_user_autostart_entry_the_daemon_runs_unprivileged_either_way"),
        },
        {
            key: "app.locale",
            label: t("settings.language"),
            group: "general",
            kind: "select",
            options: [
                { value: "en", label: t("settings.english") },
                { value: "id", label: t("settings.bahasa_indonesia") },
            ],
            consequence: t("settings.one_string_catalogue_a_missing_translation_falls_back_to_english"),
        },
        {
            key: "app.theme",
            label: t("settings.theme"),
            group: "general",
            kind: "select",
            // §3 (decided 2026-12-05): dark is the default, so it is listed first.
            options: [
                { value: "dark", label: t("settings.dark") },
                { value: "light", label: t("settings.light") },
                { value: "system", label: t("settings.system") },
            ],
            consequence: t("settings.applies_to_the_window_only_the_tray_icon_keeps_its_severity_colours"),
        },
        {
            key: "app.tray",
            label: t("settings.tray_resident"),
            group: "general",
            kind: "toggle",
            consequence: t("settings.off_means_launch_on_demand_0_mb_when_closed_but_no_tray_alerts_t_092"),
        },
        {
            key: "scope.home",
            label: t("settings.watch_home_directory"),
            group: "monitoring",
            kind: "toggle",
            consequence: t("settings.covers_agent_configs_under_home_turning_it_off_hides_most_of_the_invento"),
        },
        {
            key: "scope.projects",
            label: t("settings.watch_project_roots"),
            group: "monitoring",
            kind: "paths",
            placeholder: t("settings.home_dev_work"),
            consequence: t("settings.each_root_is_watched_to_depth_6_deeper_paths_are_not_seen"),
        },
        {
            key: "scope.extra",
            label: t("settings.extra_paths"),
            group: "monitoring",
            kind: "paths",
            placeholder: t("settings.srv_shared_env"),
            consequence: t("settings.watched_alongside_the_project_roots_same_depth_and_debounce_200_ms"),
        },
        {
            key: "detect.preset",
            label: t("settings.sensitivity"),
            group: "fidelity",
            kind: "select",
            options: [
                { value: "quiet", label: t("settings.quiet") },
                { value: "balanced", label: t("settings.balanced") },
                { value: "strict", label: t("settings.strict") },
            ],
            consequence: t("settings.quiet_drops_d3_d4_from_the_digest_d1_d2_still_page"),
        },
        {
            key: "detect.shadow_agents",
            label: t("settings.shadow_agents"),
            group: "fidelity",
            kind: "select",
            options: [
                { value: "flag", label: t("settings.flag_them") },
                { value: "ignore", label: t("settings.ignore_them") },
            ],
            consequence: t("settings.ignore_hides_agents_that_are_installed_but_never_launched_by_this_user"),
        },
        {
            key: "inventory.allow",
            label: t("settings.agent_allowlist"),
            group: "fidelity",
            kind: "list",
            placeholder: t("settings.claude_code"),
            families: AGENT_FAMILIES,
            consequence: t("settings.families_listed_here_are_expected_so_their_presence_is_not_a_finding"),
        },
        {
            key: "sensors.high_fidelity",
            label: t("settings.high_fidelity_sensors"),
            group: "fidelity",
            kind: "toggle",
            consequence: t("settings.high_fidelity_consequence"),
        },
        {
            key: "canary.tokens",
            label: t("settings.canary_tokens"),
            group: "fidelity",
            kind: "canaries",
            consequence: t("settings.canary_consequence"),
        },
        {
            key: "alerts.sinks",
            label: t("settings.channels"),
            group: "alerts",
            kind: "channels",
            consequence: t("settings.each_channel_is_contacted_only_when_an_alert_fires_or_when_send_test_is"),
        },
        {
            key: "alerts.default_privacy",
            label: t("settings.default_privacy"),
            group: "alerts",
            kind: "select",
            options: privacyLevelTable(),
            consequence: t("settings.default_privacy_consequence"),
        },
        {
            key: "alerts.digest",
            label: t("settings.digest_window"),
            group: "alerts",
            kind: "duration",
            placeholder: t("settings.4h"),
            consequence: t("settings.low_and_medium_batch_into_one_message_per_window_criticals_send_at_once"),
        },
        {
            key: "alerts.quiet_hours",
            label: t("settings.quiet_hours"),
            group: "alerts",
            kind: "window",
            placeholder: t("settings.23_00_07_00"),
            consequence: t("settings.low_and_medium_wait_for_the_window_to_close_criticals_always_pass"),
        },
        {
            key: "alerts.heartbeat_url",
            label: t("settings.dead_man_heartbeat"),
            group: "alerts",
            kind: "text",
            placeholder: t("settings.https_or_env_heartbeat_url"),
            consequence: t("settings.a_missed_heartbeat_tells_you_the_daemon_stopped_it_carries_no_incident_d"),
        },
        {
            key: "storage.retention",
            label: t("settings.retention_per_class"),
            group: "data",
            kind: "retention",
            consequence: t("settings.each_class_ages_out_on_its_own_clock_the_512_mb_cap_evicts_oldest_first"),
        },
        {
            key: "storage.export_dir",
            label: t("settings.export_folder"),
            group: "data",
            kind: "text",
            placeholder: t("settings.home_dev_agenthound_exports"),
            consequence: t("settings.where_export_bundle_writes_redacted_bundles_never_inside_a_watched_root"),
        },
        {
            key: "storage.reset",
            label: t("settings.delete_all_data"),
            group: "data",
            kind: "reset",
            consequence: t("settings.removes_every_stored_event_and_episode_the_word_to_type_is_the_confirmat"),
        },
        {
            key: "rules.channel",
            label: t("settings.rules_channel"),
            group: "advanced",
            kind: "select",
            options: [
                { value: "stable", label: t("settings.stable") },
                { value: "beta", label: t("settings.beta") },
                { value: "pinned", label: t("settings.pinned") },
            ],
            consequence: t("settings.a_rejected_bundle_is_reported_with_the_signature_error_and_the_last_good"),
        },
        {
            key: "app.config_path",
            label: t("settings.config_file"),
            group: "advanced",
            kind: "open-config",
            consequence: t("settings.opens_the_same_file_the_daemon_loads_edits_are_validated_at_the_next_wri"),
        },
        {
            key: "app.log_level",
            label: t("settings.log_level"),
            group: "advanced",
            kind: "select",
            options: [
                { value: "error", label: t("settings.error") },
                { value: "warn", label: t("settings.warn") },
                { value: "info", label: t("settings.info") },
                { value: "debug", label: t("settings.debug") },
                { value: "trace", label: t("settings.trace") },
            ],
            consequence: t("settings.debug_and_trace_keep_more_metadata_secret_values_are_never_logged_at_any"),
        },
        {
            key: "alerts.no_egress",
            label: t("tray.cut_the_cord"),
            group: "advanced",
            kind: "toggle",
            consequence: t("settings.only_file_and_stdout_sinks_remain_every_remote_channel_stops_delivering"),
        },
        {
            key: "prevent.proxy.mode",
            label: t("settings.launch_agents_through_the_masking_proxy"),
            group: "protection",
            kind: "select",
            options: [
                { value: "off", label: t("settings.off") },
                { value: "launch", label: t("settings.wrap_one_launch") },
            ],
            consequence: t("settings.wraps_one_launch_so_agents_started_elsewhere_stay_direct"),
            unavailable: t("settings.v0_3_the_settings_schema_has_no_prevent_section_yet_adr_0004"),
        },
        {
            key: "prevent.wrapper",
            label: t("settings.terminal_wrapper"),
            group: "protection",
            kind: "status",
            consequence: t("settings.installed_state_comes_from_the_shell_config_it_detects_not_from_a_flag_h"),
            unavailable: t("settings.v0_3_status_from_the_shell_config_nothing_to_toggle_yet_adr_0004"),
        },
        {
            key: "prevent.guard.mode",
            label: t("settings.config_guard"),
            group: "protection",
            kind: "select",
            options: [
                { value: "off", label: t("settings.off") },
                { value: "warn", label: t("settings.warn") },
                { value: "block", label: t("settings.block_the_launch") },
            ],
            consequence: t("settings.warns_or_refuses_an_agent_with_a_hijacked_endpoint_or_a_full_access_flag"),
            unavailable: t("settings.v0_3_depends_on_the_proxy_bundle_adr_0004"),
        },
    ];
}

export let GROUPS: Group[] = groupTable();
export let RETENTION_CLASSES: { key: string; label: string; days: number }[] = retentionTable();
export let CHANNEL_PLATFORMS: Option[] = channelPlatformTable();
export let SEVERITIES: Option[] = severityTable();
export let PRIVACY_LEVELS: Option[] = privacyLevelTable();
export let CONTROLS: Control[] = controlTable();

/** `app.locale` changed: every label is read again in the new language. */
function rebuild(): void {
    GROUPS = groupTable();
    RETENTION_CLASSES = retentionTable();
    CHANNEL_PLATFORMS = channelPlatformTable();
    SEVERITIES = severityTable();
    PRIVACY_LEVELS = privacyLevelTable();
    CONTROLS = controlTable();
}

subscribeLocale(rebuild);
