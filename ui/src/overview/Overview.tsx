// `docs/desktop.md` §2.1: one screen that answers "am I okay?" in under three seconds. Every
// string here is the daemon's own — the verdict and posture are decided by the daemon, not by
// this window — and anything `status.get` does not carry is named as missing instead of filled in.

import React from "react";

import type { Screen } from "../app/screens";
import type { Status } from "../types.generated";

export interface OverviewProps {
    status: Status;
    onNavigate: (screen: Screen) => void;
}

export function Overview({ status, onNavigate }: OverviewProps) {
    // The daemon renders posture as "<band> <score>" (`posture::render`), and "unknown" when it has
    // never scanned this machine; a first run is the one case where the wizard still has a job.
    const neverScanned = status.posture.trim() === "unknown";

    return (
        <div style={page}>
            <h1 style={title}>Overview</h1>

            <section aria-label="Verdict" style={verdictStrip}>
                <div style={verdictLabel}>Verdict</div>
                <div style={verdictValue} data-verdict>
                    {status.verdict}
                </div>
                {status.gaps.length > 0 && (
                    <div style={gapLine}>
                        Coverage incomplete: {status.gaps.length} gap(s) — {status.gaps.join(", ")}
                    </div>
                )}
            </section>

            <div style={columns}>
                <section aria-label="Posture" style={card}>
                    <h2 style={cardTitle}>Posture</h2>
                    <div style={bigNumber} data-posture>
                        {status.posture}
                    </div>
                    <p style={muted}>
                        The score, its band and the three cheapest fixes live in Doctor. This window
                        shows the number the daemon decided; it never recomputes it.
                    </p>
                    <button onClick={() => onNavigate("doctor")}>Open Doctor</button>
                </section>

                <section aria-label="Health" style={card}>
                    <h2 style={cardTitle}>Health</h2>
                    {status.sensors.length === 0 ? (
                        <p style={muted}>No sensor reported itself running. That is not health.</p>
                    ) : (
                        <ul style={list} data-sensors>
                            {status.sensors.map(sensor => (
                                <li key={sensor}>
                                    <code>{sensor}</code>
                                </li>
                            ))}
                        </ul>
                    )}
                    {status.gaps.length === 0 ? (
                        <p style={muted}>No gap reported.</p>
                    ) : (
                        <ul style={list} data-gaps>
                            {status.gaps.map(gap => (
                                <li key={gap}>
                                    gap: <code>{gap}</code>
                                </li>
                            ))}
                        </ul>
                    )}
                </section>

                <section aria-label="Activity" style={card}>
                    <h2 style={cardTitle}>Activity</h2>
                    <p style={muted}>
                        Agents running now, the last session and the last full scan are not in
                        <code> status.get</code>, so they are not shown rather than guessed.
                    </p>
                    <button onClick={() => onNavigate("timeline")}>Open Timeline</button>
                </section>
            </div>

            {neverScanned && (
                <section aria-label="First run" style={{ ...card, marginTop: "1rem" }}>
                    <h2 style={cardTitle}>This machine has never been scanned</h2>
                    <p style={muted}>
                        Coverage is unknown, not clean. The first-run setup runs the initial scan and
                        picks an alert channel; until it finishes, the verdict stays incomplete.
                    </p>
                    <button onClick={() => onNavigate("setup")}>Run first-run setup</button>
                </section>
            )}
        </div>
    );
}

const page: React.CSSProperties = { padding: "2rem", fontFamily: "system-ui", maxWidth: "1080px", margin: "0 auto" };
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1rem" };
const verdictStrip: React.CSSProperties = {
    border: "1px solid #dee2e6",
    borderRadius: "0.35rem",
    padding: "1rem 1.25rem",
    marginBottom: "1.25rem",
};
const verdictLabel: React.CSSProperties = {
    fontSize: "0.75rem",
    textTransform: "uppercase",
    letterSpacing: "0.06em",
    color: "#666",
};
const verdictValue: React.CSSProperties = { fontSize: "1.5rem", fontWeight: 600 };
const gapLine: React.CSSProperties = { marginTop: "0.5rem", fontSize: "0.85rem", color: "#856404" };
const columns: React.CSSProperties = { display: "grid", gap: "1rem", gridTemplateColumns: "repeat(auto-fit, minmax(16rem, 1fr))" };
const card: React.CSSProperties = {
    border: "1px solid #e9ecef",
    borderRadius: "0.35rem",
    padding: "1rem",
};
const cardTitle: React.CSSProperties = { fontSize: "1.05rem", marginTop: 0, marginBottom: "0.5rem" };
const bigNumber: React.CSSProperties = { fontSize: "1.75rem", fontWeight: 600, marginBottom: "0.35rem" };
const muted: React.CSSProperties = { fontSize: "0.85rem", color: "#555", lineHeight: 1.45 };
const list: React.CSSProperties = { margin: "0 0 0.5rem 1rem", padding: 0, fontSize: "0.85rem" };
