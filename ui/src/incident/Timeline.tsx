import React, { useEffect, useState } from "react";

import { ipcIncident, type IncidentBackend } from "./backend";
import type { Episode, TimelineEntry } from "./types";

// `docs/desktop.md` §2.3: episodes newest first as collapsed rows — time, agent, what was read
// (class, label, digest prefix), where it went (domain, bytes out), tier and score. Expanding
// shows the read → socket → destination join as evidence ids; never file contents, never commands.
// Suspend/resume gaps are inline, so a quiet hour can be told apart from a blind one.

export interface TimelineProps {
    backend?: IncidentBackend;
    onOpenIncident?: (id: string) => void;
}

export function Timeline({ backend = ipcIncident, onOpenIncident }: TimelineProps) {
    const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [expanded, setExpanded] = useState<string | null>(null);

    useEffect(() => {
        backend
            .timelineQuery()
            .then(setEntries)
            .catch(problem => setError(String(problem)));
    }, [backend]);

    if (error) {
        return (
            <div style={page}>
                <h1 style={title}>Timeline</h1>
                <p role="alert" style={{ color: "#dc3545" }}>
                    Timeline unavailable: {error}
                </p>
                <p style={{ color: "#666" }}>No rows are shown rather than a made-up quiet period.</p>
            </div>
        );
    }

    if (!entries) {
        return (
            <div style={page}>
                <h1 style={title}>Timeline</h1>
                <p>Loading episodes…</p>
            </div>
        );
    }

    if (entries.length === 0) {
        return (
            <div style={page}>
                <h1 style={title}>Timeline</h1>
                <p style={{ color: "#666" }}>No episodes yet. Nothing is happening, or nothing is watching.</p>
            </div>
        );
    }

    return (
        <div style={page}>
            <h1 style={title}>Timeline</h1>
            <ol style={{ listStyle: "none", padding: 0, margin: 0 }}>
                {entries.map((entry, index) =>
                    entry.kind === "gap" ? (
                        <li key={`gap-${index}`} role="note" style={gap}>
                            <strong>gap</strong> at {entry.gap.at} — no events for {entry.gap.duration} (
                            {entry.gap.reason}); this window is blind, not quiet.
                        </li>
                    ) : (
                        <EpisodeRow
                            key={entry.episode.id}
                            entry={entry.episode}
                            expanded={expanded === entry.episode.id}
                            onToggle={() =>
                                setExpanded(current => (current === entry.episode.id ? null : entry.episode.id))
                            }
                            onOpenIncident={onOpenIncident}
                        />
                    ),
                )}
            </ol>
        </div>
    );
}

function EpisodeRow({
    entry,
    expanded,
    onToggle,
    onOpenIncident,
}: {
    entry: Episode;
    expanded: boolean;
    onToggle: () => void;
    onOpenIncident?: (id: string) => void;
}) {
    return (
        <li style={row}>
            <button
                onClick={onToggle}
                data-episode={entry.id}
                aria-expanded={expanded}
                aria-label={`${entry.at}, ${entry.agent} read ${entry.read.class} ${entry.read.label}, ${entry.destination.bytes_out} bytes to ${entry.destination.domain}, ${entry.tier} severity, score ${entry.score}`}
                style={rowButton}
            >
                <span style={{ width: "4rem" }}>{entry.at}</span>
                <span style={{ flex: 1 }}>{entry.agent}</span>
                <span style={{ flex: 2 }}>
                    {entry.read.class} · {entry.read.label} · <code>{entry.read.digest}</code>
                </span>
                <span style={{ flex: 2 }}>
                    → {entry.destination.domain} · {entry.destination.bytes_out} B
                </span>
                <span style={{ width: "6rem", textAlign: "right" }}>
                    {entry.tier} · {entry.score}
                </span>
            </button>
            {expanded && (
                <div style={join}>
                    <div>
                        read <code>{entry.join.read}</code> → socket <code>{entry.join.socket}</code> →
                        destination <code>{entry.join.destination}</code>
                    </div>
                    <div style={{ color: "#666", fontSize: "0.8rem" }}>
                        Ids only: the join has no file contents and no command line.
                    </div>
                    {entry.incident_id && onOpenIncident && (
                        <button onClick={() => onOpenIncident(entry.incident_id!)}>Open incident</button>
                    )}
                </div>
            )}
        </li>
    );
}

const page: React.CSSProperties = { padding: "2rem", fontFamily: "system-ui", maxWidth: "960px", margin: "0 auto" };
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1.5rem" };
const row: React.CSSProperties = { borderBottom: "1px solid #e9ecef" };
const rowButton: React.CSSProperties = {
    display: "flex",
    gap: "0.5rem",
    width: "100%",
    textAlign: "left",
    padding: "0.5rem 0.25rem",
    background: "none",
    border: "none",
    cursor: "pointer",
    fontSize: "0.85rem",
};
const join: React.CSSProperties = { padding: "0.25rem 0.5rem 0.75rem", fontSize: "0.85rem" };
const gap: React.CSSProperties = {
    margin: "0.5rem 0",
    padding: "0.5rem",
    background: "#fff3cd",
    borderRadius: "0.25rem",
    fontSize: "0.85rem",
};
