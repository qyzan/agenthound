import React, { useEffect, useState } from "react";

import { ipcDoctor, type DoctorBackend } from "./backend";
import {
    buildMatrix,
    describeRow,
    FIDELITY_EXIT,
    type DegradedState,
    type DoctorReport,
    type Upgrade,
} from "./capabilities";

// The Doctor (`docs/desktop.md` §2.5, §8): the capability matrix for this machine — what each
// sensor sees, what it cannot, why — with one copy-paste fix per gap, and the degraded states in
// effect. States are shown as `doctor` exit-code equivalents, so the screen and the CLI agree.

export interface DoctorProps {
    backend?: DoctorBackend;
}

export function Doctor({ backend = ipcDoctor }: DoctorProps) {
    const [report, setReport] = useState<DoctorReport | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .report()
            .then(setReport)
            .catch(problem => setError(String(problem)));
    }, [backend]);

    if (error) {
        return (
            <div style={page}>
                <h1 style={title}>Doctor</h1>
                <p role="alert" style={{ color: "#dc3545" }}>
                    Doctor unavailable: {error}
                </p>
                <p style={{ color: "#666" }}>
                    Coverage is unknown right now. Nothing is shown as healthy on a guess.
                </p>
            </div>
        );
    }

    if (!report) {
        return (
            <div style={page}>
                <h1 style={title}>Doctor</h1>
                <p>Reading this machine's capabilities…</p>
            </div>
        );
    }

    const matrix = buildMatrix(report);
    const worstExit = matrix.rows.some(row => FIDELITY_EXIT[row.fidelity] !== 0) ? 3 : 0;
    const degradedCount = report.degraded.length;

    return (
        <div style={page}>
            <h1 style={title}>Doctor</h1>
            <p style={{ fontSize: "0.85rem", color: "#444" }} aria-label="doctor summary">
                {matrix.rows.filter(row => FIDELITY_EXIT[row.fidelity] === 0).length} of{" "}
                {matrix.rows.length} capabilities at full fidelity · {degradedCount} degraded state(s) ·
                doctor exit {worstExit}
            </p>

            <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "0.85rem" }}>
                <thead>
                    <tr>
                        <th style={th}>Capability</th>
                        <th style={th}>State</th>
                        <th style={th}>Sees</th>
                        <th style={th}>Cannot see</th>
                        <th style={th}>Fix</th>
                    </tr>
                </thead>
                <tbody>
                    {matrix.rows.map(row => (
                        <tr key={row.capability.id} data-capability={row.capability.id} style={tr}>
                            <td style={td}>
                                <strong>{row.capability.capability}</strong>
                                <div style={{ color: "#666" }}>
                                    {row.capability.sensor} · {row.capability.mechanism}
                                </div>
                            </td>
                            <td style={td}>
                                <div data-state={row.fidelity}>{describeRow(row)}</div>
                                <div style={{ color: "#666" }}>doctor exit {FIDELITY_EXIT[row.fidelity]}</div>
                                {row.reason && (
                                    <div style={{ color: "#666", fontSize: "0.8rem" }}>{row.reason}</div>
                                )}
                            </td>
                            <td style={td}>{row.capability.sees}</td>
                            <td style={td}>{row.capability.misses}</td>
                            <td style={td}>
                                {row.fidelity === "full" || !row.capability.upgrade ? (
                                    <span style={{ color: "#666" }}>—</span>
                                ) : (
                                    <Fix upgrade={row.capability.upgrade} label={`fix ${row.capability.id}`} />
                                )}
                            </td>
                        </tr>
                    ))}
                </tbody>
            </table>

            {matrix.unknown.length > 0 && (
                <p role="note" style={{ marginTop: "0.75rem", color: "#856404", fontSize: "0.85rem" }}>
                    The daemon reported {matrix.unknown.length} capability that this build does not know (
                    {matrix.unknown.map(state => state.id).join(", ")}); it is not shown as healthy.
                </p>
            )}

            <section aria-label="Degraded states" style={{ marginTop: "1.75rem" }}>
                <h2 style={title2}>Degraded states</h2>
                {degradedCount === 0 ? (
                    <p style={{ color: "#666", fontSize: "0.85rem" }}>None reported.</p>
                ) : (
                    <ul style={{ paddingLeft: "1.1rem", fontSize: "0.85rem" }}>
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
        <li style={{ marginBottom: "0.5rem" }} data-degraded={state.id}>
            <strong>{state.title}</strong> — {state.detail}
            <div>{state.consequence}</div>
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
        <div>
            <code data-fix style={{ fontSize: "0.8rem" }}>
                {upgrade.value}
            </code>{" "}
            <button aria-label={`copy ${label}`} onClick={copy}>
                Copy
            </button>
            {copied && <span role="status"> copied</span>}
            {failed && <span style={{ color: "#dc3545" }}> copy failed</span>}
            <div style={{ color: "#666", fontSize: "0.8rem" }}>
                {upgrade.kind === "command" ? "command" : "setting"} · {upgrade.why}
                {upgrade.needs_root && " · needs root, and stays off until you run it"}
            </div>
        </div>
    );
}

const page: React.CSSProperties = { padding: "2rem", fontFamily: "system-ui", maxWidth: "1080px", margin: "0 auto" };
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "0.75rem" };
const title2: React.CSSProperties = { fontSize: "1.05rem", marginBottom: "0.5rem" };
const th: React.CSSProperties = { textAlign: "left", borderBottom: "1px solid #dee2e6", padding: "0.35rem" };
const td: React.CSSProperties = { borderBottom: "1px solid #f1f3f5", padding: "0.35rem", verticalAlign: "top" };
const tr: React.CSSProperties = { verticalAlign: "top" };
