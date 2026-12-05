import React, { useEffect, useState } from "react";

import { ipcSettings, type SettingsBackend, type SettingsSnapshot } from "./backend";
import { familyLabel, type AgentFamily } from "./families";
import { previewPayload, type PrivacyLevel } from "./privacy";
import {
    CHANNEL_PLATFORMS,
    CONTROLS,
    GROUPS,
    PRIVACY_LEVELS,
    RETENTION_CLASSES,
    SEVERITIES,
    type Control,
    type Source,
} from "./schema";

// The forms of `docs/desktop.md` §3.1: the effective value is always visible with its source, one
// line says what the value does, nothing invalid is written, destructive actions need a typed
// word, and every remote channel is shown with the payload it would send.

export interface SettingsProps {
    backend?: SettingsBackend;
}

const DURATION = /^\d+(s|m|h|d)$/;
const WINDOW = /^([01]\d|2[0-3]):[0-5]\d-([01]\d|2[0-3]):[0-5]\d$/;

const DELETE_PHRASE = "delete all data";

export function Settings({ backend = ipcSettings }: SettingsProps) {
    const [snapshot, setSnapshot] = useState<SettingsSnapshot | null>(null);
    const [loadError, setLoadError] = useState<string | null>(null);
    const [errors, setErrors] = useState<Record<string, string>>({});

    const reload = () => {
        backend
            .load()
            .then(next => {
                setSnapshot(next);
                setLoadError(null);
            })
            .catch(error => setLoadError(String(error)));
    };

    useEffect(reload, [backend]);

    const save = async (key: string, value: unknown) => {
        setErrors(prev => {
            const next = { ...prev };
            delete next[key];
            return next;
        });
        try {
            await backend.set(key, value);
            setSnapshot(prev =>
                prev
                    ? {
                          values: { ...prev.values, [key]: value },
                          sources: { ...prev.sources, [key]: "file" as Source },
                      }
                    : prev,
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
            <div style={page}>
                <h1 style={title}>Settings</h1>
                <p role="alert" style={{ color: "#dc3545" }}>
                    Settings unavailable: {loadError}
                </p>
                <p style={{ color: "#666" }}>
                    Nothing is shown rather than defaults this window would be guessing at.
                </p>
            </div>
        );
    }

    if (!snapshot) {
        return (
            <div style={page}>
                <h1 style={title}>Settings</h1>
                <p>Loading effective settings…</p>
            </div>
        );
    }

    return (
        <div style={page}>
            <h1 style={title}>Settings</h1>
            {GROUPS.map(group => (
                <section key={group.id} style={{ marginBottom: "2rem" }} aria-label={group.title}>
                    <h2 style={groupTitle}>{group.title}</h2>
                    {CONTROLS.filter(control => control.group === group.id).map(control => (
                        <ControlRow
                            key={control.key}
                            control={control}
                            value={valueFor(control.key)}
                            source={sourceFor(control.key)}
                            error={errors[control.key]}
                            backend={backend}
                            save={save}
                            values={snapshot.values}
                            privacyLevel={
                                (valueFor("alerts.default_privacy") as PrivacyLevel | undefined) ?? "minimal"
                            }
                        />
                    ))}
                </section>
            ))}
        </div>
    );
}

const page: React.CSSProperties = {
    padding: "2rem",
    fontFamily: "system-ui",
    maxWidth: "760px",
    margin: "0 auto",
};
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1.5rem" };
const groupTitle: React.CSSProperties = {
    fontSize: "1.1rem",
    marginBottom: "0.75rem",
    borderBottom: "1px solid #dee2e6",
    paddingBottom: "0.25rem",
};
const row: React.CSSProperties = {
    display: "flex",
    justifyContent: "space-between",
    alignItems: "flex-start",
    gap: "1rem",
    padding: "0.5rem 0",
};

interface RowProps {
    control: Control;
    value: unknown;
    source: Source;
    error?: string;
    backend: SettingsBackend;
    save: (key: string, value: unknown) => Promise<void>;
    values: Record<string, unknown>;
    privacyLevel: PrivacyLevel;
}

function ControlRow({ control, value, source, error, backend, save, values, privacyLevel }: RowProps) {
    const disabled = control.unavailable !== undefined;
    return (
        <div style={row} data-key={control.key}>
            <div style={{ flex: 1 }}>
                <div style={{ fontWeight: 600 }}>{control.label}</div>
                <div style={{ fontSize: "0.85rem", color: "#555" }}>{control.consequence}</div>
                <div style={{ fontSize: "0.8rem", color: "#666", marginTop: "0.25rem" }}>
                    <code>{control.key}</code> = <code>{renderValue(control, value)}</code>{" "}
                    <span style={badge(source)}>source: {source}</span>
                    {disabled && <span style={badge("unavailable")}>{control.unavailable}</span>}
                </div>
                {error && (
                    <div role="alert" style={{ color: "#dc3545", fontSize: "0.85rem" }}>
                        {control.key}: {error}
                    </div>
                )}
            </div>
            <div style={{ minWidth: "16rem" }}>
                <Widget
                    control={control}
                    value={value}
                    disabled={disabled}
                    backend={backend}
                    save={save}
                    values={values}
                    privacyLevel={privacyLevel}
                />
            </div>
        </div>
    );
}

function renderValue(control: Control, value: unknown): string {
    if (control.kind === "channels") {
        return `${Array.isArray(value) ? value.length : 0} channel(s)`;
    }
    if (control.kind === "canaries") {
        return `${Array.isArray(value) ? value.length : 0} token(s)`;
    }
    if (control.kind === "retention") {
        return "per class (below)";
    }
    if (value === undefined || value === null) {
        return "unset";
    }
    if (typeof value === "object") {
        return JSON.stringify(value);
    }
    return String(value);
}

function badge(text: string): React.CSSProperties {
    return {
        marginLeft: "0.5rem",
        padding: "0.05rem 0.35rem",
        borderRadius: "0.25rem",
        backgroundColor: "#eef1f4",
        fontSize: "0.75rem",
    };
}

interface WidgetProps {
    control: Control;
    value: unknown;
    disabled: boolean;
    backend: SettingsBackend;
    save: (key: string, value: unknown) => Promise<void>;
    values: Record<string, unknown>;
    privacyLevel: PrivacyLevel;
}

function Widget({ control, value, disabled, backend, save, values, privacyLevel }: WidgetProps) {
    switch (control.kind) {
        case "toggle":
            return (
                <label>
                    <input
                        type="checkbox"
                        aria-label={control.label}
                        checked={value === true}
                        disabled={disabled}
                        onChange={event => save(control.key, event.target.checked)}
                    />
                </label>
            );
        case "select":
            return (
                <select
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
                            <div key={item.key} style={{ display: "flex", gap: "0.5rem", alignItems: "center" }}>
                                <span style={{ flex: 1, fontSize: "0.85rem" }}>{item.label}</span>
                                <TextField
                                    label={`${item.label} retention`}
                                    placeholder={`${item.days}d`}
                                    value={String(current)}
                                    initial={String(current)}
                                    disabled={disabled}
                                    validate={text => (DURATION.test(text) ? null : "use a window like 30d")}
                                    onCommit={text => save(key, text)}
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
        case "open-config":
            return (
                <div>
                    <code style={{ display: "block", fontSize: "0.8rem", marginBottom: "0.25rem" }}>
                        {typeof values["app.config_path"] === "string"
                            ? String(values["app.config_path"])
                            : "(default XDG path)"}
                    </code>
                    <button onClick={() => backend.openConfig()} disabled={disabled}>
                        Open in editor
                    </button>
                </div>
            );
        case "reset":
            return <DeleteAll backend={backend} />;
        case "status":
            return <span style={{ fontSize: "0.85rem", color: "#666" }}>not installed</span>;
        default:
            return null;
    }
}

function invalidHint(control: Control): string {
    return control.kind === "duration" ? "use 30s, 15m, 4h or 30d" : "use HH:MM-HH:MM";
}

function TextField({
    label,
    placeholder,
    value,
    initial,
    disabled,
    validate,
    onCommit,
}: {
    label: string;
    placeholder: string;
    value: string;
    initial: string;
    disabled: boolean;
    validate: (text: string) => string | null;
    onCommit: (text: string) => void;
}) {
    const [text, setText] = useState(value || initial);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        setText(value);
    }, [value]);

    const commit = () => {
        const problem = validate(text);
        setError(problem);
        if (problem === null) onCommit(text);
    };

    return (
        <span>
            <input
                aria-label={label}
                placeholder={placeholder}
                value={text}
                disabled={disabled}
                onChange={event => setText(event.target.value)}
                onBlur={commit}
                onKeyDown={event => {
                    if (event.key === "Enter") commit();
                }}
                style={{ width: "100%" }}
            />
            {error && (
                <span role="alert" style={{ color: "#dc3545", fontSize: "0.8rem" }}>
                    {error}
                </span>
            )}
        </span>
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
        <div>
            <ul style={{ margin: "0 0 0.25rem 1rem", padding: 0, fontSize: "0.85rem" }}>
                {items.map(item => (
                    <li key={item}>
                        <code>{item}</code>{" "}
                        <button
                            aria-label={`remove ${item}`}
                            disabled={disabled}
                            onClick={() => onChange(items.filter(other => other !== item))}
                        >
                            ×
                        </button>
                    </li>
                ))}
            </ul>
            {families.length > 0 && (
                <div style={{ display: "flex", gap: "0.25rem", marginBottom: "0.25rem" }}>
                    {/* The seeded families are pickers, not values: only the id is written, so the
                        paths shown here never change what the scan reads (T-140). */}
                    <select
                        aria-label={`${label} families`}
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
                    <button
                        aria-label={`add selected ${label} family`}
                        disabled={disabled || chosen === undefined || items.includes(picked)}
                        onClick={() => {
                            if (chosen && !items.includes(chosen.family)) onChange([...items, chosen.family]);
                        }}
                    >
                        Add family
                    </button>
                </div>
            )}
            <input
                aria-label={`add ${label}`}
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
        </div>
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
    if (!secret) return "(no secret)";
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
        } catch (problem) {
            setError(String(problem));
        }
    };

    const test = async (index: number) => {
        const result = await backend.testSink(index);
        setResults(prev => ({
            ...prev,
            [index]: result.ok
                ? "test sent"
                : `misconfigured${result.status ? ` (HTTP ${result.status})` : ""}${result.error ? `: ${result.error}` : ""}`,
        }));
    };

    return (
        <div>
            <ul style={{ margin: "0 0 0.5rem 1rem", padding: 0, fontSize: "0.85rem" }}>
                {sinks.map((sink, index) => (
                    <li key={`${sink.type}-${index}`}>
                        <strong>{sink.type}</strong> <code>{maskSecret(sink)}</code>{" "}
                        <span style={badge(`privacy: ${sink.privacy ?? privacyLevel}`)}>
                            {sink.min_severity ?? "high and up"}
                        </span>
                        <button aria-label={`test channel ${index}`} onClick={() => test(index)} disabled={disabled}>
                            Send test
                        </button>
                        <button
                            aria-label={`remove channel ${index}`}
                            disabled={disabled}
                            onClick={() => save("alerts.sinks", sinks.filter((_, other) => other !== index))}
                        >
                            Remove
                        </button>
                        {results[index] && (
                            <span role="status" style={{ marginLeft: "0.5rem", fontSize: "0.8rem" }}>
                                {results[index]}
                            </span>
                        )}
                    </li>
                ))}
            </ul>
            <div style={{ display: "grid", gap: "0.25rem", fontSize: "0.85rem" }}>
                <select aria-label="channel platform" value={platform} onChange={e => setPlatform(e.target.value)}>
                    {CHANNEL_PLATFORMS.map(option => (
                        <option key={option.value} value={option.value}>
                            {option.label}
                        </option>
                    ))}
                </select>
                <input
                    aria-label="channel secret"
                    placeholder="URL, token, or file path (stored 0600 or as keychain:)"
                    value={secret}
                    onChange={e => setSecret(e.target.value)}
                />
                {platform === "telegram" && (
                    <input
                        aria-label="channel chat id"
                        placeholder="Telegram chat id"
                        value={chatId}
                        onChange={e => setChatId(e.target.value)}
                    />
                )}
                <select aria-label="channel severity floor" value={severity} onChange={e => setSeverity(e.target.value)}>
                    {SEVERITIES.map(option => (
                        <option key={option.value} value={option.value}>
                            {option.label}
                        </option>
                    ))}
                </select>
                <select aria-label="channel privacy" value={privacy} onChange={e => setPrivacy(e.target.value)}>
                    <option value="">platform default</option>
                    {PRIVACY_LEVELS.map(option => (
                        <option key={option.value} value={option.value}>
                            {option.label}
                        </option>
                    ))}
                </select>
                <button
                    onClick={add}
                    disabled={disabled || secret.trim() === "" || (platform === "telegram" && chatId.trim() === "")}
                >
                    Add channel
                </button>
            </div>
            {error && (
                <p role="alert" style={{ color: "#dc3545", fontSize: "0.85rem" }}>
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

const VISIBILITY: Record<string, string> = {
    file: "hook URLs, without root",
    dns: "DNS names, only with capture, proxy, or high-fidelity",
    sni: "SNI, only with capture, proxy, or high-fidelity",
    payload: "payload, only with capture or proxy",
};

function Canaries({ tokens }: { tokens: CanaryView[] }) {
    if (tokens.length === 0) {
        return <span style={{ fontSize: "0.85rem", color: "#666" }}>no tokens planted</span>;
    }
    return (
        <ul style={{ margin: 0, paddingLeft: "1rem", fontSize: "0.85rem" }}>
            {tokens.map(token => (
                <li key={token.id}>
                    <strong>{token.label}</strong> — visible in {VISIBILITY[token.channel] ?? token.channel}
                </li>
            ))}
        </ul>
    );
}

function PrivacyPreview({ level }: { level: PrivacyLevel }) {
    return (
        <div style={{ marginTop: "0.5rem" }}>
            <div style={{ fontSize: "0.8rem", color: "#555" }}>
                Sample incident at <code>{level}</code>:
            </div>
            <pre
                aria-label={`privacy preview ${level}`}
                style={{
                    fontSize: "0.75rem",
                    background: "#f8f9fa",
                    padding: "0.5rem",
                    overflowX: "auto",
                    margin: 0,
                }}
            >
                {JSON.stringify(previewPayload(level), null, 2)}
            </pre>
        </div>
    );
}

function DeleteAll({ backend }: { backend: SettingsBackend }) {
    const [phrase, setPhrase] = useState("");
    const [status, setStatus] = useState<string | null>(null);
    const [error, setError] = useState<string | null>(null);

    const run = async () => {
        try {
            await backend.reset();
            setStatus("all stored data deleted");
            setPhrase("");
        } catch (problem) {
            setError(String(problem));
        }
    };

    return (
        <div>
            <input
                aria-label="confirmation phrase"
                placeholder={`type "${DELETE_PHRASE}"`}
                value={phrase}
                onChange={event => setPhrase(event.target.value)}
            />
            <button onClick={run} disabled={phrase !== DELETE_PHRASE}>
                Delete everything
            </button>
            {status && <div role="status">{status}</div>}
            {error && (
                <div role="alert" style={{ color: "#dc3545" }}>
                    {error}
                </div>
            )}
        </div>
    );
}
