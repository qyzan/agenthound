// `docs/desktop.md` §2.4 in the Calm look (`docs/design/calm/B-Incident-Dark.html`): a severity tag
// and a title in plain words, "what happened" as the recorded steps, the config delta as a diff,
// and one action panel. Everything is the daemon's: the title is `five_lines.what_happened`, the
// steps are its evidence rows, the restore buttons are its `remediation` list. Nothing here blocks
// anything (ADR-0004).

import React, { useEffect, useState } from "react";

import { Button, Card, SeverityTag, type Tone } from "../components/primitives";
import { ipcIncident, type IncidentBackend } from "./backend";
import { localTime } from "./Timeline";
import type { EvidenceItem, Incident as IncidentRecord, RemediationStep } from "./types";
import "./incident.css";

export interface IncidentProps {
    id: string;
    backend?: IncidentBackend;
    onBack?: () => void;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

// §4's severity words, which the daemon sends with the incident; the tier is a detection band and
// is never read as a severity here (AI-REL-001 is D2 with severity critical, T-178).
const SEVERITY_TONE: Record<string, Tone> = {
    critical: "critical",
    high: "high",
    medium: "warn",
    low: "warn",
};
const SEVERITY_WORD: Record<string, string> = {
    critical: "Critical",
    high: "High",
    medium: "Medium",
    low: "Low",
};

/** The one config change a diff can be drawn from: the sensor's key, old value and new one. */
interface Delta {
    key: string;
    old: string | null;
    new: string | null;
    path: string | null;
}

function deltaOf(evidence: EvidenceItem[]): Delta | null {
    for (const item of evidence) {
        const key = item.metadata.key;
        if (!key) continue;
        return {
            key,
            old: item.metadata.old ?? null,
            new: item.metadata.new ?? null,
            path: item.metadata.path ?? item.metadata.file ?? null,
        };
    }
    return null;
}

export function Incident({ id, backend = ipcIncident, onBack, revision = 0 }: IncidentProps) {
    const [incident, setIncident] = useState<IncidentRecord | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [openEvidence, setOpenEvidence] = useState<string | null>(null);
    const [includePaths, setIncludePaths] = useState(false);
    const [exported, setExported] = useState<string | null>(null);
    const [actionError, setActionError] = useState<string | null>(null);
    const [snoozed, setSnoozed] = useState(false);
    const [allowReason, setAllowReason] = useState("");
    const [allowed, setAllowed] = useState<string | null>(null);

    useEffect(() => {
        let cancelled = false;
        backend
            .incidentGet(id)
            .then((next) => {
                if (cancelled) return;
                setIncident((current) =>
                    // A batch re-reads in place; an acknowledgement the user just made outlives an
                    // answer from a daemon that has not caught up with it yet (T-176).
                    current?.acknowledged && !next.acknowledged
                        ? { ...next, acknowledged: true }
                        : next,
                );
            })
            .catch((problem) => {
                if (!cancelled) setError(String(problem));
            });
        return () => {
            cancelled = true;
        };
    }, [backend, id, revision]);

    if (error) {
        return (
            <div className="ah-incident">
                <h1 className="ah-incident-title">Incident</h1>
                <p role="alert" className="ah-banner">
                    Incident unavailable: {error}
                </p>
                <p className="ah-muted">
                    Without the daemon there is no incident to show, and none is invented.
                </p>
            </div>
        );
    }

    if (!incident) {
        return (
            <div className="ah-incident">
                <h1 className="ah-incident-title">Incident</h1>
                <p className="ah-muted">Loading incident…</p>
            </div>
        );
    }

    const severity = incident.severity ?? "";
    // §2.4: a snooze that has not ended yet is shown as one, with the local time it ends, rather
    // than offering to snooze the incident twice (T-181).
    const snoozedUntil = snoozeEnds(incident.snoozed_until);
    const tone = SEVERITY_TONE[severity] ?? "warn";
    const delta = deltaOf(incident.evidence);

    const ack = async () => {
        try {
            await backend.ack(incident.id);
            setIncident(current => (current ? { ...current, acknowledged: true } : current));
        } catch (problem) {
            setActionError(String(problem));
        }
    };

    // §2.4: a snooze hides the incident from the badge for a window; `backend.snooze` already
    // exists, so the panel offers the same hour the menu does.
    const snooze = async () => {
        try {
            await backend.snooze(incident.id, 60);
            setSnoozed(true);
        } catch (problem) {
            setActionError(String(problem));
        }
    };

    // §6.1: only a D3/D4 finding can be allowlisted, and only for the destination its config
    // delta names — the value the daemon will store as an origin. D1/D2 never offer it (T-220).
    const allowValue =
        (incident.tier === "D3" || incident.tier === "D4") &&
        delta?.new &&
        /^https?:\/\//i.test(delta.new)
            ? delta.new
            : null;

    const allow = async () => {
        if (!allowValue || allowReason.trim() === "") return;
        try {
            const entry = await backend.allow("destination", allowValue, allowReason.trim());
            setAllowed(entry.value);
            setActionError(null);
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
        <div className="ah-incident">
            <header className="ah-incident-header">
                <div className="ah-incident-heading">
                    <SeverityTag tone={tone} label={SEVERITY_WORD[severity] ?? "Severity not reported"} />
                    <h1 className="ah-incident-title">{incident.five_lines.what_happened}</h1>
                    <p className="ah-muted">
                        Rule <code>{incident.rule}</code> · incident <code>{incident.id}</code>
                    </p>
                </div>
                {onBack && (
                    <Button variant="secondary" onClick={onBack}>
                        Back to Activity
                    </Button>
                )}
            </header>

            <div className="ah-incident-grid">
                <div className="ah-incident-main">
                    <Card title="What happened">
                        <ol className="ah-story" aria-label="What happened, step by step">
                            {incident.evidence.map(item => (
                                <li key={item.id} className="ah-story-step">
                                    <span className="ah-story-time">
                                        {localTime(item.metadata.ts) || "—"}
                                    </span>
                                    <span className="ah-story-dot" aria-hidden="true" />
                                    <span>{item.description}</span>
                                </li>
                            ))}
                        </ol>

                        {delta && (
                            <figure className="ah-diff" aria-label="Configuration change">
                                <figcaption className="ah-diff-title">
                                    {delta.path ? <code>{delta.path}</code> : "config change"}{" "}
                                    · <code>{delta.key}</code>
                                </figcaption>
                                <div className="ah-diff-line ah-diff-removed" data-diff-removed>
                                    <span aria-hidden="true">−</span>{" "}
                                    <span className="ah-diff-text">
                                        {delta.old === null || delta.old === ""
                                            ? "(not set before this change)"
                                            : delta.old}
                                    </span>
                                </div>
                                <div className="ah-diff-line ah-diff-added" data-diff-added>
                                    <span aria-hidden="true">+</span>{" "}
                                    <span className="ah-diff-text">
                                        {delta.new === null || delta.new === ""
                                            ? "(removed)"
                                            : delta.new}
                                    </span>
                                </div>
                            </figure>
                        )}

                        <section aria-label="Summary" className="ah-summary">
                            <FiveLines incident={incident} />
                            <div className="ah-muted" style={{ marginTop: "0.5rem" }}>
                                evidence {incident.evidence.length} events
                            </div>
                        </section>
                    </Card>

                    <Card>
                        <details>
                            <summary className="ah-technical-summary">Technical details</summary>
                            <section aria-label="Technical details" className="ah-technical">
                                <dl className="ah-dl">
                                    <dt>rule</dt>
                                    <dd>
                                        <code>{incident.rule}</code>
                                    </dd>
                                    <dt>tier</dt>
                                    <dd>{incident.tier}</dd>
                                    <dt>score</dt>
                                    <dd>
                                        {incident.score} · threshold {incident.threshold}{" "}
                                        (contribution{" "}
                                        {Math.max(0, incident.score - incident.threshold)})
                                    </dd>
                                    <dt>evidence</dt>
                                    <dd>
                                        {incident.evidence.map(item => item.id).join(", ") ||
                                            "none reported"}
                                    </dd>
                                </dl>
                                {/* Ids live here, not on the story: a step is a time and a
                                    sentence (T-181). */}
                                <ul className="ah-evidence-list">
                                    {incident.evidence.map(item => (
                                        <li key={item.id} className="ah-evidence">
                                            <button
                                                className="ah-evidence-row"
                                                aria-expanded={openEvidence === item.id}
                                                aria-label={`evidence ${item.id}`}
                                                onClick={() =>
                                                    setOpenEvidence(current =>
                                                        current === item.id ? null : item.id,
                                                    )
                                                }
                                            >
                                                <code>{item.id}</code> — {item.description}
                                            </button>
                                            {openEvidence === item.id && (
                                                <dl className="ah-dl">
                                                    {Object.entries(item.metadata).map(
                                                        ([key, value]) => (
                                                            <React.Fragment key={key}>
                                                                <dt>{key}</dt>
                                                                <dd>{value}</dd>
                                                            </React.Fragment>
                                                        ),
                                                    )}
                                                </dl>
                                            )}
                                        </li>
                                    ))}
                                </ul>
                            </section>
                        </details>
                    </Card>

                    <Card title="Export">
                        <label className="ah-export-toggle">
                            <input
                                type="checkbox"
                                checked={includePaths}
                                onChange={event => setIncludePaths(event.target.checked)}
                            />{" "}
                            include paths and hosts
                        </label>
                        <Button variant="secondary" onClick={exportBundle}>
                            Export a safe report
                        </Button>
                        {exported && <span className="ah-muted"> written to {exported}</span>}
                    </Card>
                </div>

                <aside aria-label="Remediation" className="ah-action-panel">
                    <h2 className="ah-card-title">What to do</h2>
                    <p className="ah-muted">Did you change this yourself? If not, undo it.</p>
                    {incident.remediation.length === 0 ? (
                        <p className="ah-muted">No remediation step was reported.</p>
                    ) : (
                        <ol className="ah-remediation">
                            {incident.remediation.map((step, index) => (
                                <RemediationRow key={`${step.action}-${index}`} step={step} />
                            ))}
                        </ol>
                    )}
                    <Button
                        variant="primary"
                        onClick={ack}
                        disabled={incident.acknowledged}
                    >
                        {incident.acknowledged ? "Reviewed" : "It was me — mark as reviewed"}
                    </Button>
                    <Button
                        variant="secondary"
                        onClick={snooze}
                        disabled={snoozed || snoozedUntil !== null}
                    >
                        {snoozedUntil
                            ? `Reminded until ${snoozedUntil}`
                            : snoozed
                              ? "Reminded for 1 h"
                              : "Remind me in an hour"}
                    </Button>
                    {allowValue && (
                        <div className="ah-allow">
                            <label className="ah-muted" htmlFor="ah-allow-reason">
                                {allowed
                                    ? `Allowed ${allowed}: D3/D4 findings about it stay evidence.`
                                    : "This destination yours? A reason is required — D1/D2 still page."}
                            </label>
                            {!allowed && (
                                <>
                                    <input
                                        id="ah-allow-reason"
                                        type="text"
                                        value={allowReason}
                                        placeholder="why this destination is yours"
                                        onChange={event => setAllowReason(event.target.value)}
                                    />
                                    <Button
                                        variant="quiet"
                                        onClick={allow}
                                        disabled={allowReason.trim() === ""}
                                    >
                                        Allow this destination
                                    </Button>
                                </>
                            )}
                        </div>
                    )}
                    <p className="ah-muted">
                        Every step is reversible and user-run; nothing here blocks or quarantines.
                    </p>
                </aside>
            </div>

            {actionError && (
                <p role="alert" className="ah-banner">
                    {actionError}
                </p>
            )}
        </div>
    );
}

/** When a running snooze ends, as the local `HH:MM`; `null` when there is none left to run. */
function snoozeEnds(until: number | null | undefined): string | null {
    if (until === null || until === undefined) return null;
    const ms = until * 1000;
    if (ms <= Date.now()) return null;
    return localTime(new Date(ms).toISOString()) || null;
}

function FiveLines({ incident }: { incident: IncidentRecord }) {
    // `what_happened` is the screen's title, so the contract repeats only the other four lines.
    const lines: { key: keyof IncidentRecord["five_lines"]; label: string }[] = [
        { key: "who", label: "who" },
        { key: "where", label: "where" },
        { key: "why", label: "why" },
        { key: "do_next", label: "next" },
    ];
    return (
        <dl className="ah-dl">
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
        <li className="ah-remediation-step">
            <div>
                <strong>{step.action}</strong> — {step.label}
            </div>
            <code className="ah-muted">{step.target}</code>
            {step.command && (
                <div className="ah-command">
                    <code data-command>{step.command}</code>{" "}
                    <Button
                        variant="quiet"
                        aria-label={`copy ${step.action} command`}
                        onClick={copy}
                    >
                        Copy command
                    </Button>
                    {copied && <span role="status"> copied</span>}
                    {failed && <span className="ah-banner"> copy failed</span>}
                </div>
            )}
        </li>
    );
}
