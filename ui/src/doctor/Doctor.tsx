import React, { useEffect, useState } from "react";

import { Button, Pill, SeverityTag } from "../components/primitives";
import "../components/screen.css";
import { ipcDoctor, type DoctorBackend } from "./backend";
import {
    buildMatrix,
    describeRow,
    FIDELITY_EXIT,
    type DegradedState,
    type DoctorReport,
    type Upgrade,
} from "./capabilities";
import "./doctor.css";

// The Doctor (`docs/desktop.md` §2.5, §8): the capability matrix for this machine — what each
// sensor sees, what it cannot, why — with one copy-paste fix per gap, and the degraded states in
// effect. States are shown as `doctor` exit-code equivalents, so the screen and the CLI agree.

export interface DoctorProps {
    backend?: DoctorBackend;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

export function Doctor({ backend = ipcDoctor, revision = 0 }: DoctorProps) {
    const [report, setReport] = useState<DoctorReport | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .report()
            .then(setReport)
            .catch(problem => setError(String(problem)));
    }, [backend, revision]);

    if (error) {
        return (
            <div className="ah-screen ah-doctor">
                <h1 className="ah-screen-title">Doctor</h1>
                <p role="alert" className="ah-banner">
                    Doctor unavailable: {error}
                </p>
                <p className="ah-muted">Coverage is unknown right now. Nothing is shown as healthy on a guess.</p>
            </div>
        );
    }

    if (!report) {
        return (
            <div className="ah-screen ah-doctor">
                <h1 className="ah-screen-title">Doctor</h1>
                <p className="ah-muted">Reading this machine's capabilities…</p>
            </div>
        );
    }

    const matrix = buildMatrix(report);
    const worstExit = matrix.rows.some(row => FIDELITY_EXIT[row.fidelity] !== 0) ? 3 : 0;
    const degradedCount = report.degraded.length;

    return (
        <div className="ah-screen ah-doctor">
            <h1 className="ah-screen-title">Doctor</h1>
            <p className="ah-doctor-summary" aria-label="doctor summary">
                {matrix.rows.filter(row => FIDELITY_EXIT[row.fidelity] === 0).length} of{" "}
                {matrix.rows.length} capabilities at full fidelity · {degradedCount} degraded state(s) ·
                doctor exit {worstExit}
            </p>

            <ul className="ah-capabilities">
                {matrix.rows.map(row => (
                    <li
                        key={row.capability.id}
                        data-capability={row.capability.id}
                        className="ah-capability"
                    >
                        <div className="ah-capability-head">
                            <strong>{row.capability.capability}</strong>
                            <Pill tone={row.fidelity === "full" ? "ok" : row.fidelity === "none" ? "critical" : "warn"}>
                                <span data-state={row.fidelity}>{describeRow(row)}</span>
                            </Pill>
                            <span className="ah-capability-exit">doctor exit {FIDELITY_EXIT[row.fidelity]}</span>
                        </div>
                        <div className="ah-capability-meta">
                            {row.capability.sensor} · {row.capability.mechanism}
                        </div>
                        <dl className="ah-capability-sees">
                            <dt>Sees</dt>
                            <dd>{row.capability.sees}</dd>
                            <dt>Cannot see</dt>
                            <dd>{row.capability.misses}</dd>
                        </dl>
                        {row.reason && <div className="ah-muted">{row.reason}</div>}
                        {row.fidelity === "full" || !row.capability.upgrade ? (
                            <div className="ah-muted">—</div>
                        ) : (
                            <Fix upgrade={row.capability.upgrade} label={`fix ${row.capability.id}`} />
                        )}
                    </li>
                ))}
            </ul>

            {matrix.unknown.length > 0 && (
                <p role="note" className="ah-banner">
                    The daemon reported {matrix.unknown.length} capability that this build does not know (
                    {matrix.unknown.map(state => state.id).join(", ")}); it is not shown as healthy.
                </p>
            )}

            <section aria-label="Degraded states" className="ah-degraded">
                <h2 className="ah-section-title">Degraded states</h2>
                {degradedCount === 0 ? (
                    <p className="ah-muted">None reported.</p>
                ) : (
                    <ul className="ah-degraded-list">
                        {report.degraded.map(state => (
                            <DegradedItem key={state.id} state={state} />
                        ))}
                    </ul>
                )}
            </section>
        </div>
    );
}

function DegradedItem({ state }: { state: DegradedState }) {
    return (
        <li data-degraded={state.id} className="ah-degraded-item">
            <div>
                <SeverityTag tone="warn" label="Degraded" /> <strong>{state.title}</strong> — {state.detail}
            </div>
            <div className="ah-muted">{state.consequence}</div>
            {state.fix && <Fix upgrade={state.fix} label={`fix ${state.id}`} />}
        </li>
    );
}

function Fix({ upgrade, label }: { upgrade: Upgrade; label: string }) {
    const [copied, setCopied] = useState(false);
    const [failed, setFailed] = useState(false);

    const copy = async () => {
        try {
            await navigator.clipboard.writeText(upgrade.value);
            setCopied(true);
            setFailed(false);
        } catch {
            setFailed(true);
        }
    };

    return (
        <div className="ah-fix">
            <div className="ah-fix-command">
                <code data-fix>{upgrade.value}</code>
                <Button variant="quiet" aria-label={`copy ${label}`} onClick={copy}>
                    Copy
                </Button>
                {copied && (
                    <span role="status" className="ah-fix-status">
                        {" "}
                        copied
                    </span>
                )}
                {failed && <span className="ah-fix-failed"> copy failed</span>}
            </div>
            <div className="ah-muted">
                {upgrade.kind === "command" ? "command" : "setting"} · {upgrade.why}
                {upgrade.needs_root && " · needs root, and stays off until you run it"}
            </div>
        </div>
    );
}
