// Every control of `docs/desktop.md` §3, one entry per backing key, in the order the spec lists
// them. The window renders this table; a key that is missing here cannot be reached from the app,
// so the "every key" promise is a list that a test can walk.
//
// `unavailable` marks a control the build cannot back yet (§3.1 rule 5: privilege and v0.3 work
// are shown, not silently requested). It is shown with its reason, never as a working toggle.

import { AGENT_FAMILIES, type AgentFamily } from "./families";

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

export const GROUPS: Group[] = [
    { id: "general", title: "General" },
    { id: "monitoring", title: "Monitoring" },
    { id: "fidelity", title: "Fidelity" },
    { id: "alerts", title: "Alerts" },
    { id: "data", title: "Data" },
    { id: "advanced", title: "Advanced" },
    { id: "protection", title: "Protection (v0.3)" },
];

/// Retention classes, with the days the store uses when the map has no entry for them
/// (`crates/core/src/store/mod.rs` `RetentionClass::days`).
export const RETENTION_CLASSES: { key: string; label: string; days: number }[] = [
    { key: "incident", label: "Incidents and tamper evidence", days: 90 },
    { key: "d1d2", label: "D1/D2 evidence", days: 30 },
    { key: "d3d4", label: "D3/D4 debugging data", days: 7 },
    { key: "raw_file_read", label: "Bulk raw file reads", days: 1 },
];

export const CHANNEL_PLATFORMS: Option[] = [
    { value: "file", label: "File (local JSONL)" },
    { value: "slack", label: "Slack webhook" },
    { value: "telegram", label: "Telegram bot" },
    { value: "webhook", label: "Generic webhook" },
];

export const SEVERITIES: Option[] = [
    { value: "low", label: "low and up" },
    { value: "medium", label: "medium and up" },
    { value: "high", label: "high and up" },
    { value: "critical", label: "critical only" },
];

export const PRIVACY_LEVELS: Option[] = [
    { value: "minimal", label: "minimal" },
    { value: "standard", label: "standard" },
    { value: "verbose", label: "verbose" },
];

export const CONTROLS: Control[] = [
    {
        key: "app.autostart",
        label: "Start at login",
        group: "general",
        kind: "toggle",
        consequence: "Adds a per-user autostart entry; the daemon runs unprivileged either way.",
    },
    {
        key: "app.locale",
        label: "Language",
        group: "general",
        kind: "select",
        options: [
            { value: "en", label: "English" },
            { value: "id", label: "Bahasa Indonesia" },
        ],
        consequence: "One string catalogue; a missing translation falls back to English.",
    },
    {
        key: "app.theme",
        label: "Theme",
        group: "general",
        kind: "select",
        // §3 (decided 2026-12-05): dark is the default, so it is listed first.
        options: [
            { value: "dark", label: "Dark" },
            { value: "light", label: "Light" },
            { value: "system", label: "System" },
        ],
        consequence: "Applies to the window only; the tray icon keeps its severity colours.",
    },
    {
        key: "app.tray",
        label: "Tray resident",
        group: "general",
        kind: "toggle",
        consequence: "Off means launch on demand: 0 MB when closed, but no tray alerts (T-092).",
    },
    {
        key: "scope.home",
        label: "Watch home directory",
        group: "monitoring",
        kind: "toggle",
        consequence: "Covers agent configs under $HOME; turning it off hides most of the inventory.",
    },
    {
        key: "scope.projects",
        label: "Watch project roots",
        group: "monitoring",
        kind: "paths",
        placeholder: "/home/dev/work",
        consequence: "Each root is watched to depth 6; deeper paths are not seen.",
    },
    {
        key: "scope.extra",
        label: "Extra paths",
        group: "monitoring",
        kind: "paths",
        placeholder: "/srv/shared/.env",
        consequence: "Watched alongside the project roots, same depth and debounce (200 ms).",
    },
    {
        key: "detect.preset",
        label: "Sensitivity",
        group: "monitoring",
        kind: "select",
        options: [
            { value: "quiet", label: "Quiet" },
            { value: "balanced", label: "Balanced" },
            { value: "strict", label: "Strict" },
        ],
        consequence: "Quiet drops D3/D4 from the digest; D1/D2 still page.",
    },
    {
        key: "detect.shadow_agents",
        label: "Shadow agents",
        group: "monitoring",
        kind: "select",
        options: [
            { value: "flag", label: "Flag them" },
            { value: "ignore", label: "Ignore them" },
        ],
        consequence: "Ignore hides agents that are installed but never launched by this user.",
    },
    {
        key: "inventory.allow",
        label: "Agent allowlist",
        group: "monitoring",
        kind: "list",
        placeholder: "claude-code",
        families: AGENT_FAMILIES,
        consequence: "Families listed here are expected, so their presence is not a finding.",
    },
    {
        key: "sensors.high_fidelity",
        label: "High-fidelity sensors",
        group: "fidelity",
        kind: "toggle",
        consequence:
            "Needs root: `agenthound sensors enable --high-fidelity` (eBPF/ES profiling); stays unavailable until you run it.",
    },
    {
        key: "canary.tokens",
        label: "Canary tokens",
        group: "fidelity",
        kind: "canaries",
        consequence:
            "Hook URLs are visible without root; DNS/SNI or payload markers need capture, proxy, or high-fidelity.",
    },
    {
        key: "alerts.sinks",
        label: "Channels",
        group: "alerts",
        kind: "channels",
        consequence: "Each channel is contacted only when an alert fires or when Send test is pressed.",
    },
    {
        key: "alerts.default_privacy",
        label: "Default privacy",
        group: "alerts",
        kind: "select",
        options: PRIVACY_LEVELS,
        consequence:
            "minimal sends rule id, severity, agent family and path class; paths, hosts and key names stay local.",
    },
    {
        key: "alerts.digest",
        label: "Digest window",
        group: "alerts",
        kind: "duration",
        placeholder: "4h",
        consequence: "Low and medium batch into one message per window; criticals send at once.",
    },
    {
        key: "alerts.quiet_hours",
        label: "Quiet hours",
        group: "alerts",
        kind: "window",
        placeholder: "23:00-07:00",
        consequence: "Low and medium wait for the window to close; criticals always pass.",
    },
    {
        key: "alerts.heartbeat_url",
        label: "Dead-man heartbeat",
        group: "alerts",
        kind: "text",
        placeholder: "https://… or env:HEARTBEAT_URL",
        consequence: "A missed heartbeat tells you the daemon stopped; it carries no incident data.",
    },
    {
        key: "storage.retention",
        label: "Retention per class",
        group: "data",
        kind: "retention",
        consequence: "Each class ages out on its own clock; the 512 MB cap evicts oldest first.",
    },
    {
        key: "storage.export_dir",
        label: "Export folder",
        group: "data",
        kind: "text",
        placeholder: "/home/dev/agenthound-exports",
        consequence: "Where `export.bundle` writes redacted bundles; never inside a watched root.",
    },
    {
        key: "storage.reset",
        label: "Delete all data",
        group: "data",
        kind: "reset",
        consequence: "Removes every stored event and episode. The word to type is the confirmation.",
    },
    {
        key: "rules.channel",
        label: "Rules channel",
        group: "advanced",
        kind: "select",
        options: [
            { value: "stable", label: "Stable" },
            { value: "beta", label: "Beta" },
            { value: "pinned", label: "Pinned" },
        ],
        consequence: "A rejected bundle is reported with the signature error and the last-good date.",
    },
    {
        key: "app.config_path",
        label: "Config file",
        group: "advanced",
        kind: "open-config",
        consequence: "Opens the same file the daemon loads; edits are validated at the next write.",
    },
    {
        key: "app.log_level",
        label: "Log level",
        group: "advanced",
        kind: "select",
        options: [
            { value: "error", label: "Error" },
            { value: "warn", label: "Warn" },
            { value: "info", label: "Info" },
            { value: "debug", label: "Debug" },
            { value: "trace", label: "Trace" },
        ],
        consequence: "Debug and trace keep more metadata; secret values are never logged at any level.",
    },
    {
        key: "alerts.no_egress",
        label: "Cut the cord",
        group: "advanced",
        kind: "toggle",
        consequence: "Only file and stdout sinks remain; every remote channel stops delivering.",
    },
    {
        key: "prevent.proxy.mode",
        label: "Launch agents through the masking proxy",
        group: "protection",
        kind: "select",
        options: [
            { value: "off", label: "Off" },
            { value: "launch", label: "Wrap one launch" },
        ],
        consequence: "Wraps one launch, so agents started elsewhere stay direct.",
        unavailable: "v0.3 — the settings schema has no `prevent` section yet (ADR-0004).",
    },
    {
        key: "prevent.wrapper",
        label: "Terminal wrapper",
        group: "protection",
        kind: "status",
        consequence: "Installed state comes from the shell config it detects, not from a flag here.",
        unavailable: "v0.3 — status from the shell config; nothing to toggle yet (ADR-0004).",
    },
    {
        key: "prevent.guard.mode",
        label: "Config guard",
        group: "protection",
        kind: "select",
        options: [
            { value: "off", label: "Off" },
            { value: "warn", label: "Warn" },
            { value: "block", label: "Block the launch" },
        ],
        consequence: "Warns or refuses an agent with a hijacked endpoint or a full-access flag.",
        unavailable: "v0.3 — depends on the proxy bundle (ADR-0004).",
    },
];
