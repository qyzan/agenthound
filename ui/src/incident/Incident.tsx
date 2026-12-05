import React, { useEffect, useState } from "react";

import { ipcIncident, type IncidentBackend } from "./backend";
import type { Incident as IncidentRecord, RemediationStep } from "./types";

// `docs/desktop.md` §2.4: Summary (the canonical five lines + evidence count), Why it fired
// (rule id, tier, score contribution, threshold), Evidence (ids with one-line descriptions,
// expandable to metadata), Remediation (ordered, reversible: a button or a copyable command),
// Export (copy-safe bundle, paths and hosts optional). Nothing here blocks anything: prevention
// stays opt-in (ADR-0004).

export interface IncidentProps {
    id: string;
    backend?: IncidentBackend;
    onBack?: () => void;
}

export function Incident({ id, backend = ipcIncident, onBack }: IncidentProps) {
    const [incident, setIncident] = useState<IncidentRecord | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [openEvidence, setOpenEvidence] = useState<string | null>(null);
    const [includePaths, setIncludePaths] = useState(false);
    const [exported, setExported] = useState<string | null>(null);
    const [actionError, setActionError] = useState<string | null>(null);
    const [snoozed, setSnoozed] = useState(false);

    useEffect(() => {
        backend
            .incidentGet(id)
            .then(setIncident)
            .catch(problem => setError(String(problem)));
    }, [backend, id]);

    if (error) {
        return (
            <div style={page}>
                <h1 style={title}>Incident</h1>
                <p role="alert" style={{ color: "#dc3545" }}>
                    Incident unavailable: {error}
                </p>
                <p style={{ color: "#666" }}>
                    Without the daemon there is no incident to show, and none is invented.
                </p>
            </div>
        );
    }

    if (!incident) {
        return (
            <div style={page}>
                <h1 style={title}>Incident</h1>
                <p>Loading incident…</p>
            </div>
        );
    }

    const ack = async () => {
        try {
            await backend.ack(incident.id);
            setIncident(current => (current ? { ...current, acknowledged: true } : current));
        } catch (problem) {
            setActionError(String(problem));
        }
    };

    // §2.4: a snooze hides the incident from the badge for a window; `backend.snooze` already
    // exists, so the screen offers the same hour the menu does.
    const snooze = async () => {
        try {
            await backend.snooze(incident.id, 60);
            setSnoozed(true);
        } catch (problem) {
            setActionError(String(problem));
        }
    };

    const exportBundle = async () => {
        try {
            const bundle = await backend.exportBundle(incident.id, { include_paths: includePaths });
            setExported(bundle.path);
        } catch (problem) {
            setActionError(String(problem));
        }
    };

    return (
        <div style={page}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "baseline" }}>
                <h1 style={title}>{incident.rule}</h1>
                {onBack && <button onClick={onBack}>Back to timeline</button>}
            </div>

            <section aria-label="Summary" style={block}>
                <h2 style={blockTitle}>Summary</h2>
                <FiveLines incident={incident} />
                <div style={{ fontSize: "0.85rem", color: "#555", marginTop: "0.5rem" }}>
                    evidence {incident.evidence.length} events
                </div>
                <div style={{ marginTop: "0.5rem", display: "flex", gap: "0.5rem" }}>
                    <button onClick={ack} disabled={incident.acknowledged}>
                        {incident.acknowledged ? "Acknowledged" : "Acknowledge"}
                    </button>
                    <button onClick={snooze} disabled={snoozed}>
                        {snoozed ? "Snoozed 1 h" : "Snooze 1 h"}
                    </button>
                </div>
            </section>

            <section aria-label="Why it fired" style={block}>
                <h2 style={blockTitle}>Why it fired</h2>
                <dl style={dl}>
                    <dt>rule</dt>
                    <dd>
                        <code>{incident.rule}</code>
                    </dd>
                    <dt>tier</dt>
                    <dd>{incident.tier}</dd>
                    <dt>score</dt>
                    <dd>
                        {incident.score} · threshold {incident.threshold} (contribution{" "}
                        {Math.max(0, incident.score - incident.threshold)})
                    </dd>
                </dl>
            </section>

            <section aria-label="Evidence" style={block}>
                <h2 style={blockTitle}>Evidence</h2>
                <ul style={{ listStyle: "none", padding: 0, margin: 0 }}>
                    {incident.evidence.map(item => (
                        <li key={item.id} style={{ borderBottom: "1px solid #e9ecef", padding: "0.25rem 0" }}>
                            <button
                                aria-expanded={openEvidence === item.id}
                                aria-label={`evidence ${item.id}`}
                                onClick={() =>
                                    setOpenEvidence(current => (current === item.id ? null : item.id))
                                }
                                style={{ background: "none", border: "none", cursor: "pointer", textAlign: "left" }}
                            >
                                <code>{item.id}</code> — {item.description}
                            </button>
                            {openEvidence === item.id && (
                                <dl style={dl}>
                                    {Object.entries(item.metadata).map(([key, value]) => (
                                        <React.Fragment key={key}>
                                            <dt>{key}</dt>
                                            <dd>{value}</dd>
                                        </React.Fragment>
                                    ))}
                                </dl>
                            )}
                        </li>
                    ))}
                </ul>
            </section>

            <section aria-label="Remediation" style={block}>
                <h2 style={blockTitle}>Remediation</h2>
                <ol style={{ paddingLeft: "1.25rem" }}>
                    {incident.remediation.map((step, index) => (
                        <RemediationRow key={`${step.action}-${index}`} step={step} />
                    ))}
                </ol>
                <p style={{ fontSize: "0.8rem", color: "#666" }}>
                    Every step is reversible and user-run; nothing here blocks or quarantines.
                </p>
            </section>

            <section aria-label="Export" style={block}>
                <h2 style={blockTitle}>Export</h2>
                <label style={{ display: "block", marginBottom: "0.5rem", fontSize: "0.85rem" }}>
                    <input
                        type="checkbox"
                        checked={includePaths}
                        onChange={event => setIncludePaths(event.target.checked)}
                    />{" "}
                    include paths and hosts
                </label>
                <button onClick={exportBundle}>Export bundle</button>
                {exported && <span style={{ marginLeft: "0.5rem" }}>written to {exported}</span>}
            </section>

            {actionError && (
                <p role="alert" style={{ color: "#dc3545" }}>
                    {actionError}
                </p>
            )}
        </div>
    );
}

function FiveLines({ incident }: { incident: IncidentRecord }) {
    const lines: { key: keyof IncidentRecord["five_lines"]; label: string }[] = [
        { key: "what_happened", label: "what happened" },
        { key: "who", label: "who" },
        { key: "where", label: "where" },
        { key: "why", label: "why" },
        { key: "do_next", label: "next" },
    ];
    return (
        <dl style={dl}>
            {lines.map(line => (
                <React.Fragment key={line.key}>
                    <dt>{line.label}</dt>
                    <dd>{incident.five_lines[line.key]}</dd>
                </React.Fragment>
            ))}
        </dl>
    );
}

function RemediationRow({ step }: { step: RemediationStep }) {
    const [copied, setCopied] = useState(false);
    const [failed, setFailed] = useState(false);

    const copy = async () => {
        if (!step.command) return;
        try {
            await navigator.clipboard.writeText(step.command);
            setCopied(true);
            setFailed(false);
        } catch {
            setFailed(true);
        }
    };

    return (
        <li style={{ marginBottom: "0.5rem", fontSize: "0.85rem" }}>
            <div>
                <strong>{step.action}</strong> — {step.label}
            </div>
            <code style={{ fontSize: "0.8rem" }}>{step.target}</code>
            {step.command && (
                <div>
                    <code data-command style={{ fontSize: "0.8rem" }}>
                        {step.command}
                    </code>{" "}
                    <button aria-label={`copy ${step.action} command`} onClick={copy}>
                        Copy command
                    </button>
                    {copied && <span role="status"> copied</span>}
                    {failed && <span style={{ color: "#dc3545" }}> copy failed</span>}
                </div>
            )}
        </li>
    );
}

const page: React.CSSProperties = { padding: "2rem", fontFamily: "system-ui", maxWidth: "760px", margin: "0 auto" };
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1rem" };
const block: React.CSSProperties = { marginBottom: "1.75rem" };
const blockTitle: React.CSSProperties = {
    fontSize: "1.05rem",
    borderBottom: "1px solid #dee2e6",
    paddingBottom: "0.25rem",
    marginBottom: "0.5rem",
};
const dl: React.CSSProperties = {
    display: "grid",
    gridTemplateColumns: "max-content 1fr",
    gap: "0.25rem 1rem",
    margin: 0,
    fontSize: "0.85rem",
};
