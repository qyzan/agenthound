import React, { useEffect, useState } from "react";

import "../components/screen.css";
import { Button } from "../components/primitives";
import {
    ipcSettings,
    type SettingsBackend,
    type SettingsSnapshot,
    type SnoozeView,
    DAEMON_STOPPED_EVENT,
    SETTING_SAVED_EVENT,
} from "./backend";
import { stopDaemon as ipcStopDaemon } from "../ipc_client";
import { familyLabel, type AgentFamily } from "./families";
import { previewPayload, type PrivacyLevel } from "./privacy";
import "./settings.css";
import {
    CHANNEL_PLATFORMS,
    CONTROLS,
    GROUPS,
    PRIVACY_LEVELS,
    RETENTION_CLASSES,
    SEVERITIES,
    type Control,
    type GroupId,
    type Source,
} from "./schema";
import { setLocale, t } from "../i18n/en";

// The forms of `docs/desktop.md` §3.1: the effective value is always visible with its source, one
// line says what the value does, nothing invalid is written, destructive actions need a typed
// word, and every remote channel is shown with the payload it would send.

export interface SettingsProps {
    backend?: SettingsBackend;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
    /**
     * `status.get`'s `rules_bundle` (T-232): the channel's bundle this run is using and its date,
     * the one shipped with the binary, or the refusal that kept the last good one (ADR-0011 §5).
     */
    rulesBundle?: string;
    /** `daemon.stop`, the one action in Monitoring that is not a key; tests pass their own. */
    stopDaemon?: () => Promise<void>;
}

const DURATION = /^\d+(s|m|h|d)$/;
const WINDOW = /^([01]\d|2[0-3]):[0-5]\d-([01]\d|2[0-3]):[0-5]\d$/;

export function Settings({
    backend = ipcSettings,
    revision = 0,
    rulesBundle,
    stopDaemon = ipcStopDaemon,
}: SettingsProps) {
    const [snapshot, setSnapshot] = useState<SettingsSnapshot | null>(null);
    const [loadError, setLoadError] = useState<string | null>(null);
    const [errors, setErrors] = useState<Record<string, string>>({});
    // T-290: a change is written the moment it is made, so each row says when it was saved.
    const [saved, setSaved] = useState<Record<string, number>>({});
    // Which fields hold text the user typed and has not committed; a batch must not replace them.
    const [drafts, setDrafts] = useState<Record<string, boolean>>({});
    const dirty = Object.values(drafts).some(Boolean);
    const [section, setSection] = useState<GroupId>(GROUPS[0].id);
    // T-287: the raw key, value and source are for people who read the config file; off by default.
    const [showKeys, setShowKeys] = useState(false);

    const noteDraft = (key: string, unsaved: boolean) =>
        setDrafts(prev => (prev[key] === unsaved ? prev : { ...prev, [key]: unsaved }));

    const reload = () => {
        backend
            .load()
            .then(next => {
                setSnapshot(next);
                setLocale(next.values["app.locale"] === "id" ? "id" : "en");
                setLoadError(null);
            })
            .catch(error => setLoadError(String(error)));
    };

    // While anything is dirty the answer is skipped rather than replacing the draft (T-176); the
    // snapshot that is already on screen keeps its value and source.
    useEffect(() => {
        if (dirty) return;
        reload();
    }, [backend, revision, dirty]);

    const save = async (key: string, value: unknown) => {
        setErrors(prev => {
            const next = { ...prev };
            delete next[key];
            return next;
        });
        try {
            await backend.set(key, value);
            // §3: the language is the one setting whose effect is visible at once, in this
            // window, without waiting for the daemon's next batch (T-240).
            if (key === "app.locale") setLocale(value === "id" ? "id" : "en");
            setSnapshot(prev =>
                prev
                    ? {
                          values: { ...prev.values, [key]: value },
                          sources: { ...prev.sources, [key]: "file" as Source },
                      }
                    : prev,
            );
            window.dispatchEvent(new CustomEvent(SETTING_SAVED_EVENT, { detail: key }));
            const at = Date.now();
            setSaved(prev => ({ ...prev, [key]: at }));
            window.setTimeout(
                () =>
                    setSaved(prev => {
                        if (prev[key] !== at) return prev;
                        const next = { ...prev };
                        delete next[key];
                        return next;
                    }),
                2500,
            );
        } catch (error) {
            setErrors(prev => ({ ...prev, [key]: String(error) }));
        }
    };

    // A value the daemon never sent is unknown, not a default: showing a default here would make
    // the window disagree with the daemon it is supposed to mirror (§3.1 rule 1).
    const valueFor = (key: string) => (snapshot ? snapshot.values[key] : undefined);
    const sourceFor = (key: string) => (snapshot ? snapshot.sources[key] ?? "default" : "default");

    if (loadError) {
        return (
            <div className="ah-screen ah-settings">
                <h1 className="ah-screen-title">{t("settings.settings")}</h1>
                <p role="alert" className="ah-banner">
                    {t("settings.settings_unavailable")}{loadError}
                </p>
                <p className="ah-muted">
                    {t("settings.nothing_is_shown_rather_than_defaults_this_window_would_be_guessing_at")}</p>
            </div>
        );
    }

    if (!snapshot) {
        return (
            <div className="ah-screen ah-settings">
                <h1 className="ah-screen-title">{t("settings.settings")}</h1>
                <p className="ah-muted">{t("settings.loading_effective_settings")}</p>
            </div>
        );
    }

    const tabKeys = (event: React.KeyboardEvent, index: number) => {
        const step = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
        if (step === 0) return;
        const next = GROUPS[(index + step + GROUPS.length) % GROUPS.length];
        setSection(next.id);
        document.getElementById(`settings-tab-${next.id}`)?.focus();
    };

    return (
        <div className="ah-screen ah-settings">
            <h1 className="ah-screen-title">{t("settings.settings")}</h1>
            {/* T-287: one section at a time behind a sub-tab bar. The other panels stay mounted
                (hidden), so a draft typed in one is not lost when another is opened. */}
            <div role="tablist" aria-label={t("settings.sections")} className="ah-subtabs">
                {GROUPS.map((group, index) => (
                    <Button
                        key={group.id}
                        variant="tab"
                        role="tab"
                        id={`settings-tab-${group.id}`}
                        aria-selected={section === group.id}
                        aria-controls={`settings-panel-${group.id}`}
                        tabIndex={section === group.id ? 0 : -1}
                        onClick={() => setSection(group.id)}
                        onKeyDown={event => tabKeys(event, index)}
                    >
                        {group.title}
                    </Button>
                ))}
            </div>
            {GROUPS.map(group => {
                const controls = CONTROLS.filter(control => control.group === group.id);
                const row = (control: Control) => (
                    <ControlRow
                        key={control.key}
                        control={control}
                        value={valueFor(control.key)}
                        source={sourceFor(control.key)}
                        error={errors[control.key]}
                        saved={saved[control.key] !== undefined}
                        backend={backend}
                        save={save}
                        values={snapshot.values}
                        onDraft={noteDraft}
                        showKeys={showKeys}
                        privacyLevel={
                            (valueFor("alerts.default_privacy") as PrivacyLevel | undefined) ?? "minimal"
                        }
                    />
                );
                return (
                    <div
                        key={group.id}
                        role="tabpanel"
                        id={`settings-panel-${group.id}`}
                        aria-labelledby={`settings-tab-${group.id}`}
                        hidden={section !== group.id}
                        className="ah-settings-panel"
                    >
                        <section className="ah-settings-group" aria-label={group.title}>
                            <div className="ah-box">
                                {group.id === "advanced" && (
                                    <div className="ah-setting" data-testid="show-config-keys">
                                        <div className="ah-setting-copy">
                                            <div className="ah-setting-label">{t("settings.show_config_keys")}</div>
                                            <div className="ah-setting-consequence">
                                                {t("settings.show_config_keys_hint")}
                                            </div>
                                        </div>
                                        <div className="ah-setting-widget">
                                            <Switch
                                                label={t("settings.show_config_keys")}
                                                checked={showKeys}
                                                onChange={setShowKeys}
                                            />
                                        </div>
                                    </div>
                                )}
                                {group.id === "monitoring" && <DaemonStop stop={stopDaemon} />}
                                {controls.filter(control => control.kind !== "reset").map(row)}
                            </div>
                            {group.id === "advanced" && rulesBundle && (
                                <p className="ah-setting-note" data-testid="rules-bundle">
                                    {/* T-232: the bundle the daemon reports, so "stable" is not a promise
                                        without a date beside it (ADR-0011 §5). */}
                                    {t("settings.rules_bundle_in_use")}{rulesBundle}
                                </p>
                            )}
                        </section>
                        {group.id === "alerts" && <Snoozes backend={backend} revision={revision} />}
                        {controls.some(control => control.kind === "reset") && (
                            <section
                                className="ah-settings-group ah-danger"
                                aria-label={t("settings.danger_zone")}
                            >
                                <h2 className="ah-section-title ah-danger-title">{t("settings.danger_zone")}</h2>
                                <div className="ah-box ah-box-danger">
                                    {controls.filter(control => control.kind === "reset").map(row)}
                                </div>
                            </section>
                        )}
                    </div>
                );
            })}
        </div>
    );
}

interface RowProps {
    control: Control;
    value: unknown;
    source: Source;
    error?: string;
    saved?: boolean;
    backend: SettingsBackend;
    save: (key: string, value: unknown) => Promise<void>;
    values: Record<string, unknown>;
    onDraft: (key: string, dirty: boolean) => void;
    privacyLevel: PrivacyLevel;
    showKeys: boolean;
}

/** Controls that are lists or forms get the whole row width under their label. */
const WIDE_KINDS: Control["kind"][] = ["paths", "list", "channels", "retention", "canaries", "open-config"];

function ControlRow({
    control,
    value,
    source,
    error,
    backend,
    save,
    values,
    onDraft,
    privacyLevel,
    showKeys,
    saved,
}: RowProps) {
    const disabled = control.unavailable !== undefined;
    return (
        <div
            className="ah-setting"
            data-key={control.key}
            data-wide={WIDE_KINDS.includes(control.kind) ? "true" : undefined}
        >
            <div className="ah-setting-copy">
                <div className="ah-setting-label">{control.label}</div>
                <div className="ah-setting-consequence">{control.consequence}</div>
                {/* §3.1 rule 1: the effective value and its source stay on screen for every key. */}
                {(showKeys || disabled) && (
                    <div className="ah-setting-value">
                        {showKeys && (
                            <>
                                <code>{control.key}</code> = <code>{renderValue(control, value)}</code>{" "}
                                <span className={pillClass("source")}>{t("settings.source")}{sourceLabel(source)}</span>
                            </>
                        )}
                        {disabled && <span className={pillClass("unavailable")}>{control.unavailable}</span>}
                    </div>
                )}
                {error && (
                    <div role="alert" className="ah-setting-error">
                        {t("settings.not_saved")} {error}
                    </div>
                )}
            </div>
            <div className="ah-setting-widget">
                <Widget
                    control={control}
                    value={value}
                    disabled={disabled}
                    backend={backend}
                    save={save}
                    values={values}
                    onDraft={unsaved => onDraft(control.key, unsaved)}
                    privacyLevel={privacyLevel}
                />
                <span role="status" aria-live="polite" className="ah-setting-saved" data-shown={saved ? "true" : undefined}>
                    {saved ? t("settings.saved") : ""}
                </span>
            </div>
        </div>
    );
}

function renderValue(control: Control, value: unknown): string {
    if (control.kind === "channels") {
        return t("settings.count_channel_s", {
            count: Array.isArray(value) ? value.length : 0,
        });
    }
    if (control.kind === "canaries") {
        return t("settings.count_token_s", {
            count: Array.isArray(value) ? value.length : 0,
        });
    }
    if (control.kind === "retention") {
        return t("settings.per_class_below");
    }
    if (value === undefined || value === null) {
        return t("settings.unset");
    }
    if (typeof value === "object") {
        return JSON.stringify(value);
    }
    return String(value);
}

function pillClass(kind: "source" | "unavailable" | "privacy"): string {
    return `ah-pill ah-pill-neutral ah-setting-${kind}`;
}

/** Where an effective value came from, in the window's current language. */
function sourceLabel(source: Source): string {
    switch (source) {
        case "file":
            return t("settings.source_file");
        case "env":
            return t("settings.source_env");
        case "policy":
            return t("settings.source_policy");
        default:
            return t("settings.source_default");
    }
}

/** A channel's severity floor or a sink's, as the window's language words it. */
function severityLabel(value: string | undefined): string {
    switch (value) {
        case "low":
            return t("settings.severity_low");
        case "medium":
            return t("settings.severity_medium");
        case "critical":
            return t("settings.severity_critical");
        default:
            return t("settings.severity_high");
    }
}

/** A privacy level's word, as the window's language words it. */
function privacyLabel(value: string | undefined): string {
    switch (value) {
        case "standard":
            return t("settings.standard");
        case "verbose":
            return t("settings.verbose");
        default:
            return t("settings.minimal");
    }
}

interface WidgetProps {
    control: Control;
    value: unknown;
    disabled: boolean;
    backend: SettingsBackend;
    save: (key: string, value: unknown) => Promise<void>;
    values: Record<string, unknown>;
    onDraft: (unsaved: boolean) => void;
    privacyLevel: PrivacyLevel;
}

function Widget({
    control,
    value,
    disabled,
    backend,
    save,
    values,
    onDraft,
    privacyLevel,
}: WidgetProps) {
    switch (control.kind) {
        case "toggle":
            return (
                <Switch
                    label={control.label}
                    checked={value === true}
                    disabled={disabled}
                    onChange={next => save(control.key, next)}
                />
            );
        case "select":
            return (
                <select
                    className="ah-select"
                    aria-label={control.label}
                    value={typeof value === "string" ? value : ""}
                    disabled={disabled}
                    onChange={event => save(control.key, event.target.value)}
                >
                    {control.options?.map(option => (
                        <option key={option.value} value={option.value}>
                            {option.label}
                        </option>
                    ))}
                </select>
            );
        case "duration":
        case "window": {
            const pattern = control.kind === "duration" ? DURATION : WINDOW;
            return (
                <TextField
                    label={control.label}
                    placeholder={control.placeholder ?? ""}
                    value={typeof value === "string" ? value : ""}
                    initial={typeof value === "string" ? value : ""}
                    disabled={disabled}
                    validate={text => (text === "" ? null : pattern.test(text) ? null : invalidHint(control))}
                    onCommit={text => save(control.key, text === "" ? null : text)}
                    onDraft={onDraft}
                />
            );
        }
        case "text":
            return (
                <TextField
                    label={control.label}
                    placeholder={control.placeholder ?? ""}
                    value={typeof value === "string" ? value : ""}
                    initial={typeof value === "string" ? value : ""}
                    disabled={disabled}
                    validate={() => null}
                    onCommit={text => save(control.key, text === "" ? null : text)}
                    onDraft={onDraft}
                />
            );
        case "paths":
        case "list":
            return (
                <ListEditor
                    label={control.label}
                    placeholder={control.placeholder ?? ""}
                    items={Array.isArray(value) ? (value as string[]) : []}
                    families={control.families}
                    disabled={disabled}
                    onChange={items => save(control.key, items)}
                />
            );
        case "retention":
            return (
                <div>
                    {RETENTION_CLASSES.map(item => {
                        const key = `storage.retention.${item.key}`;
                        const current = values[key] ?? `${item.days}d`;
                        return (
                            <div key={item.key} className="ah-retention-row">
                                <span className="ah-retention-label">{item.label}</span>
                                <TextField
                                    label={t("settings.label_retention", { label: item.label })}
                                    placeholder={t("settings.days_d", { days: item.days })}
                                    value={String(current)}
                                    initial={String(current)}
                                    disabled={disabled}
                                    validate={text => (DURATION.test(text) ? null : t("settings.use_a_window_like_30d"))}
                                    onCommit={text => save(key, text)}
                                    onDraft={onDraft}
                                />
                            </div>
                        );
                    })}
                </div>
            );
        case "channels":
            return (
                <Channels
                    sinks={Array.isArray(value) ? (value as SinkView[]) : []}
                    backend={backend}
                    save={save}
                    disabled={disabled}
                    privacyLevel={privacyLevel}
                />
            );
        case "canaries":
            return <Canaries tokens={Array.isArray(value) ? (value as CanaryView[]) : []} />;
        case "open-config": {
            // The shell opens the file the daemon reported; with no path there is nothing to open.
            const configPath =
                typeof values["app.config_path"] === "string"
                    ? String(values["app.config_path"])
                    : null;
            return (
                <div className="ah-channel-form">
                    <code className="ah-setting-path">
                        {configPath ?? t("settings.default_xdg_path")}
                    </code>
                    <Button
                        variant="secondary"
                        className="ah-button-small"
                        onClick={() => {
                            if (configPath) void backend.openConfig(configPath);
                        }}
                        disabled={disabled || configPath === null}
                    >
                        {t("settings.open_in_editor")}</Button>
                </div>
            );
        }
        case "reset":
            return <DeleteAll backend={backend} />;
        case "status":
            return <span className="ah-setting-aside">{t("settings.not_installed")}</span>;
        default:
            return null;
    }
}

/** A real switch: a button with `role="switch"`, so Space/Enter flip it and a reader says on/off. */
function Switch({
    label,
    checked,
    disabled = false,
    onChange,
}: {
    label: string;
    checked: boolean;
    disabled?: boolean;
    onChange: (next: boolean) => void;
}) {
    return (
        <button
            type="button"
            role="switch"
            className="ah-switch"
            aria-label={label}
            aria-checked={checked}
            disabled={disabled}
            onClick={() => onChange(!checked)}
        >
            <span className="ah-switch-thumb" aria-hidden="true" />
        </button>
    );
}

function invalidHint(control: Control): string {
    return control.kind === "duration"
        ? t("settings.use_30s_15m_4h_or_30d")
        : t("settings.use_hh_mm_hh_mm");
}

function TextField({
    label,
    placeholder,
    value,
    initial,
    disabled,
    validate,
    onCommit,
    onDraft,
}: {
    label: string;
    placeholder: string;
    value: string;
    initial: string;
    disabled: boolean;
    validate: (text: string) => string | null;
    onCommit: (text: string) => void;
    /** Reports a draft the user has typed and not committed, so a batch does not overwrite it. */
    onDraft?: (dirty: boolean) => void;
}) {
    const [text, setText] = useState(value || initial);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        setText(value);
    }, [value]);

    const commit = () => {
        const problem = validate(text);
        setError(problem);
        if (problem === null) {
            onCommit(text);
            onDraft?.(false);
        }
    };

    return (
        <div>
            <input
                className="ah-input"
                aria-label={label}
                placeholder={placeholder}
                value={text}
                disabled={disabled}
                onChange={event => {
                    const next = event.target.value;
                    setText(next);
                    onDraft?.(next !== initial);
                }}
                onBlur={commit}
                onKeyDown={event => {
                    if (event.key === "Enter") commit();
                }}
            />
            {error && (
                <span role="alert" className="ah-field-error">
                    {error}
                </span>
            )}
        </div>
    );
}

function ListEditor({
    label,
    placeholder,
    items,
    families = [],
    disabled,
    onChange,
}: {
    label: string;
    placeholder: string;
    items: string[];
    families?: AgentFamily[];
    disabled: boolean;
    onChange: (items: string[]) => void;
}) {
    const [text, setText] = useState("");
    const [picked, setPicked] = useState(families[0]?.family ?? "");
    const chosen = families.find(entry => entry.family === picked);
    return (
        <ul className="ah-box ah-box-list">
            {items.map(item => (
                <li key={item} className="ah-box-row">
                    <code>{item}</code>
                    <Button
                        variant="quiet"
                        className="ah-button-small"
                        aria-label={t("settings.remove_item", { item })}
                        disabled={disabled}
                        onClick={() => onChange(items.filter(other => other !== item))}
                    >
                        ×
                    </Button>
                </li>
            ))}
            {families.length > 0 && (
                <li className="ah-box-row ah-box-add">
                    {/* The seeded families are pickers, not values: only the id is written, so the
                        paths shown here never change what the scan reads (T-140). */}
                    <select
                        className="ah-select"
                        aria-label={t("settings.label_families", { label })}
                        value={picked}
                        disabled={disabled}
                        onChange={event => setPicked(event.target.value)}
                    >
                        {families.map(entry => (
                            <option key={entry.family} value={entry.family}>
                                {familyLabel(entry)}
                            </option>
                        ))}
                    </select>
                    <Button
                        variant="secondary"
                        className="ah-button-small"
                        aria-label={t("settings.add_selected_label_family", { label })}
                        disabled={disabled || chosen === undefined || items.includes(picked)}
                        onClick={() => {
                            if (chosen && !items.includes(chosen.family)) onChange([...items, chosen.family]);
                        }}
                    >
                        {t("settings.add_family")}</Button>
                </li>
            )}
            <li className="ah-box-row ah-box-add">
                <span className="ah-box-add-label" aria-hidden="true">{t("settings.add_row")}</span>
                <input
                    className="ah-input"
                    aria-label={t("settings.add_item", { label })}
                    placeholder={placeholder}
                    value={text}
                    disabled={disabled}
                    onChange={event => setText(event.target.value)}
                    onKeyDown={event => {
                        const entry = text.trim();
                        if (event.key === "Enter" && entry !== "" && !items.includes(entry)) {
                            onChange([...items, entry]);
                            setText("");
                        }
                    }}
                />
            </li>
        </ul>
    );
}

interface SinkView {
    type: string;
    path?: string;
    webhook?: string;
    url?: string;
    token?: string;
    chat_id?: string;
    command?: string[];
    min_severity?: string;
    privacy?: string;
}

function maskSecret(sink: SinkView): string {
    const secret = sink.webhook ?? sink.url ?? sink.token ?? sink.path ?? (sink.command ?? []).join(" ");
    if (!secret) return t("settings.no_secret");
    const head = secret.slice(0, 12);
    return `${head}••••`;
}

function Channels({
    sinks,
    backend,
    save,
    disabled,
    privacyLevel,
}: {
    sinks: SinkView[];
    backend: SettingsBackend;
    save: (key: string, value: unknown) => Promise<void>;
    disabled: boolean;
    privacyLevel: PrivacyLevel;
}) {
    const [platform, setPlatform] = useState("file");
    const [secret, setSecret] = useState("");
    // Telegram needs two values; `chat_id: ""` is refused by the daemon's validation, so the
    // editor asks for it instead of writing a channel that cannot be saved (T-149).
    const [chatId, setChatId] = useState("");
    const [severity, setSeverity] = useState("high");
    const [privacy, setPrivacy] = useState<string>("");
    const [results, setResults] = useState<Record<number, string>>({});
    const [error, setError] = useState<string | null>(null);
    const [adding, setAdding] = useState(false);

    const add = async () => {
        const entry: Record<string, unknown> = { type: platform };
        if (platform === "file") entry.path = secret;
        else if (platform === "slack") entry.webhook = secret;
        else if (platform === "telegram") {
            entry.token = secret;
            entry.chat_id = chatId;
        } else entry.url = secret;
        entry.min_severity = severity;
        if (privacy !== "") entry.privacy = privacy;
        try {
            await save("alerts.sinks", [...sinks, entry]);
            setSecret("");
            setChatId("");
            setError(null);
            setAdding(false);
        } catch (problem) {
            setError(String(problem));
        }
    };

    const test = async (index: number) => {
        const result = await backend.testSink(index);
        setResults(prev => ({
            ...prev,
            [index]: result.ok
                ? t("settings.test_sent")
                : `${t("settings.misconfigured")}${result.status ? t("settings.http_status", { status: result.status }) : ""}${result.error ? `: ${result.error}` : ""}`,
        }));
    };

    return (
        <div className="ah-channels">
            <ul className="ah-box ah-box-list">
                {sinks.map((sink, index) => (
                    <li key={`${sink.type}-${index}`} className="ah-box-row ah-channel-row">
                        <strong>{sink.type}</strong> <code>{maskSecret(sink)}</code>{" "}
                        <span className={pillClass("privacy")}>
                            {t("settings.privacy")}{privacyLabel(sink.privacy ?? privacyLevel)}
                        </span>
                        <span className="ah-setting-privacy">
                            {severityLabel(sink.min_severity)}
                        </span>
                        <span className="ah-box-spacer" />
                        <Button
                            variant="secondary"
                            className="ah-button-small"
                            aria-label={t("settings.test_channel_index", { index })}
                            onClick={() => test(index)}
                            disabled={disabled}
                        >
                            {t("settings.send_test")}</Button>
                        <Button
                            variant="quiet"
                            className="ah-button-small"
                            aria-label={t("settings.remove_channel_index", { index })}
                            disabled={disabled}
                            onClick={() => save("alerts.sinks", sinks.filter((_, other) => other !== index))}
                        >
                            {t("settings.remove")}</Button>
                        {results[index] && (
                            <span role="status" className="ah-setting-aside">
                                {results[index]}
                            </span>
                        )}
                    </li>
                ))}
                <li className="ah-box-row ah-box-add-trigger">
                    <Button
                        variant="quiet"
                        aria-expanded={adding}
                        disabled={disabled}
                        onClick={() => setAdding(!adding)}
                    >
                        {t("settings.add_channel_row")}</Button>
                </li>
                {adding && (
                    <li className="ah-box-row ah-channel-form-row">
                        <div className="ah-channel-form">
                            <select className="ah-select" aria-label={t("settings.channel_platform")} value={platform} onChange={e => setPlatform(e.target.value)}>
                                {CHANNEL_PLATFORMS.map(option => (
                                    <option key={option.value} value={option.value}>
                                        {option.label}
                                    </option>
                                ))}
                            </select>
                            <input
                                className="ah-input"
                                aria-label={t("settings.channel_secret")}
                                placeholder={t("settings.url_token_or_file_path_stored_0600_or_as_keychain")}
                                value={secret}
                                onChange={e => setSecret(e.target.value)}
                            />
                            <p className="ah-field-hint">{t("settings.channel_secret_help")}</p>
                            {platform === "telegram" && (
                                <input
                                    className="ah-input"
                                    aria-label={t("settings.channel_chat_id")}
                                    placeholder={t("settings.telegram_chat_id")}
                                    value={chatId}
                                    onChange={e => setChatId(e.target.value)}
                                />
                            )}
                            <select className="ah-select" aria-label={t("settings.channel_severity_floor")} value={severity} onChange={e => setSeverity(e.target.value)}>
                                {SEVERITIES.map(option => (
                                    <option key={option.value} value={option.value}>
                                        {option.label}
                                    </option>
                                ))}
                            </select>
                            <select className="ah-select" aria-label={t("settings.channel_privacy")} value={privacy} onChange={e => setPrivacy(e.target.value)}>
                                <option value="">{t("settings.platform_default")}</option>
                                {PRIVACY_LEVELS.map(option => (
                                    <option key={option.value} value={option.value}>
                                        {option.label}
                                    </option>
                                ))}
                            </select>
                            <Button
                                variant="secondary"
                                className="ah-button-small"
                                onClick={add}
                                disabled={disabled || secret.trim() === "" || (platform === "telegram" && chatId.trim() === "")}
                            >
                                {t("settings.add_channel")}</Button>
                        </div>
                    </li>
                )}
            </ul>
            {error && (
                <p role="alert" className="ah-field-error">
                    {error}
                </p>
            )}
            <PrivacyPreview level={(privacy as PrivacyLevel) || privacyLevel} />
        </div>
    );
}

interface CanaryView {
    id: string;
    label: string;
    channel: string;
}

/** What a canary's channel can see, in the language the window is drawing now. */
function visibilityLabel(channel: string): string {
    switch (channel) {
        case "file":
            return t("settings.hook_urls_without_root");
        case "dns":
            return t("settings.dns_names_only_with_capture_proxy_or_high_fidelity");
        case "sni":
            return t("settings.sni_only_with_capture_proxy_or_high_fidelity");
        case "payload":
            return t("settings.payload_only_with_capture_or_proxy");
        default:
            return channel;
    }
}

function Canaries({ tokens }: { tokens: CanaryView[] }) {
    if (tokens.length === 0) {
        return <span className="ah-setting-aside">{t("settings.no_tokens_planted")}</span>;
    }
    return (
        <ul className="ah-box ah-box-list">
            {tokens.map(token => (
                <li key={token.id} className="ah-box-row">
                    <strong>{token.label}</strong> {t("settings.visible_in")}{visibilityLabel(token.channel)}
                </li>
            ))}
        </ul>
    );
}

/**
 * `daemon.stop`: ending the monitor is not a setting, so it is a two-step action — the first click
 * arms it, because stopping leaves the window with §8's notice until it is started again.
 */
function DaemonStop({ stop }: { stop: () => Promise<void> }) {
    const [confirming, setConfirming] = useState(false);
    const [busy, setBusy] = useState(false);
    const [stopped, setStopped] = useState(false);
    const [error, setError] = useState<string | null>(null);

    const run = async () => {
        if (!confirming) {
            setConfirming(true);
            return;
        }
        setBusy(true);
        setError(null);
        try {
            await stop();
            setStopped(true);
            window.dispatchEvent(new CustomEvent(DAEMON_STOPPED_EVENT));
        } catch (problem) {
            setError(String(problem));
            setConfirming(false);
        } finally {
            setBusy(false);
        }
    };

    return (
        <div className="ah-setting" data-testid="stop-daemon">
            <div className="ah-setting-copy">
                <div className="ah-setting-label">{t("settings.stop_daemon")}</div>
                <div className="ah-setting-consequence">{t("settings.stop_daemon_hint")}</div>
                {stopped && <div role="status">{t("settings.daemon_stopped")}</div>}
                {error && (
                    <div role="alert" className="ah-field-error">
                        {t("settings.stop_daemon_failed")}{error}
                    </div>
                )}
            </div>
            <div className="ah-setting-widget">
                <Button
                    variant="secondary"
                    className="ah-button-danger"
                    onClick={() => void run()}
                    disabled={busy || stopped}
                >
                    {confirming ? t("settings.stop_daemon_confirm") : t("settings.stop_daemon")}
                </Button>
            </div>
        </div>
    );
}

/**
 * §6: a snooze is shown while it runs, with the second it ends — nothing is muted for good, so
 * the window always says when the silence stops (T-222).
 */
function Snoozes({ backend, revision }: { backend: SettingsBackend; revision: number }) {
    const [entries, setEntries] = useState<SnoozeView[] | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .snoozes()
            .then(next => {
                setEntries(next);
                setError(null);
            })
            .catch(problem => setError(String(problem)));
    }, [backend, revision]);

    return (
        <section className="ah-settings-group" aria-label={t("settings.snoozes")}>
            <h2 className="ah-section-title">{t("settings.snoozes")}</h2>
            <p className="ah-muted">
                {t("settings.a_muted_rule_or_project_is_silent_until_its_end_time_nothing_is_muted_fo")}</p>
            {error && (
                <p role="alert" className="ah-banner">
                    {t("settings.snoozes_unavailable")}{error}
                </p>
            )}
            {entries && entries.length === 0 && <p className="ah-muted">{t("settings.nothing_is_snoozed")}</p>}
            {entries && entries.length > 0 && (
                <ul className="ah-box ah-box-list ah-snoozes">
                    {entries.map(entry => (
                        <li key={entry.id} className="ah-box-row">
                            <strong>{entry.value}</strong> ({entry.scope}{t("settings.silent_until")}{" "}
                            {snoozeEnd(entry.until)}
                            {entry.reason ? t("settings.reason_suffix", { reason: entry.reason }) : ""}
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );
}

/** When a running snooze ends, in the user's own zone. */
function snoozeEnd(until: number): string {
    return new Date(until * 1000).toLocaleString(undefined, {
        month: "short",
        day: "numeric",
        hour: "2-digit",
        minute: "2-digit",
    });
}

function PrivacyPreview({ level }: { level: PrivacyLevel }) {
    return (
        <div>
            <div className="ah-setting-aside">
                {t("settings.sample_incident_at")}<code>{level}</code>:
            </div>
            <pre aria-label={t("settings.privacy_preview_level", { level })} className="ah-privacy-preview">
                {JSON.stringify(previewPayload(level), null, 2)}
            </pre>
        </div>
    );
}

function DeleteAll({ backend }: { backend: SettingsBackend }) {
    const [phrase, setPhrase] = useState("");
    const [status, setStatus] = useState<string | null>(null);
    const [error, setError] = useState<string | null>(null);
    // The typed confirmation, in the language on screen; nothing is written by typing it.
    const required = t("settings.delete_phrase");

    const run = async () => {
        try {
            await backend.reset();
            setStatus(t("settings.all_stored_data_deleted"));
            setPhrase("");
        } catch (problem) {
            setError(String(problem));
        }
    };

    return (
        <div className="ah-channel-form">
            <input
                className="ah-input"
                aria-label={t("settings.confirmation_phrase")}
                placeholder={t("settings.type_phrase", { phrase: required })}
                value={phrase}
                onChange={event => setPhrase(event.target.value)}
            />
            <Button variant="secondary" className="ah-button-danger" onClick={run} disabled={phrase !== required}>
                {t("settings.delete_everything")}</Button>
            {status && <div role="status">{status}</div>}
            {error && (
                <div role="alert" className="ah-field-error">
                    {error}
                </div>
            )}
        </div>
    );
}
