// `docs/desktop.md` §2.3 in the Calm look: episodes newest first as a calm list — time, agent, what
// was read (class, label, digest), where it went (domain, bytes out), tier and score. A config
// incident recorded no such pair, so its row names the rule's title and the subject instead (T-179).
// The time is the stored timestamp in the user's own zone: the daemon's `at` is UTC and cannot be
// re-zoned. Expanding shows the read → socket → destination join as evidence ids; a config row
// changed no such pair, so it shows the key and old → new the sensor recorded instead (T-189).
// Never file contents, never commands. Suspend/resume gaps are inline and hatched, so a quiet hour can be told
// apart from a blind one.

import React, { useEffect, useState } from "react";

import { Button } from "../components/primitives";
import { ipcIncident, type IncidentBackend } from "./backend";
import type { Episode, TimelineEntry } from "./types";
import "./timeline.css";

export interface TimelineProps {
    backend?: IncidentBackend;
    onOpenIncident?: (id: string) => void;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

/** The stored RFC 3339 `ts` in the user's own zone; the daemon's `at` is a UTC `HH:MM`. */
export function localTime(ts: string | undefined): string {
    if (!ts) return "";
    const date = new Date(ts);
    if (Number.isNaN(date.getTime())) return "";
    return new Intl.DateTimeFormat(undefined, { hour: "2-digit", minute: "2-digit" }).format(date);
}

export function Timeline({
    backend = ipcIncident,
    onOpenIncident,
    revision = 0,
}: TimelineProps) {
    const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [expanded, setExpanded] = useState<string | null>(null);

    useEffect(() => {
        backend
            .timelineQuery()
            .then(setEntries)
            .catch(problem => setError(String(problem)));
    }, [backend, revision]);

    if (error) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">Activity</h1>
                <p role="alert" className="ah-banner">
                    Activity unavailable: {error}
                </p>
                <p className="ah-muted">No rows are shown rather than a made-up quiet period.</p>
            </div>
        );
    }

    if (!entries) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">Activity</h1>
                <p className="ah-muted">Loading episodes…</p>
            </div>
        );
    }

    if (entries.length === 0) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">Activity</h1>
                <p className="ah-muted">
                    No episodes yet. Nothing is happening, or nothing is watching.
                </p>
            </div>
        );
    }

    return (
        <div className="ah-activity">
            <h1 className="ah-screen-title">Activity</h1>
            <ol className="ah-activity-list">
                {entries.map((entry, index) =>
                    entry.kind === "gap" ? (
                        <li key={`gap-${index}`} role="note" className="ah-gap">
                            <span className="ah-gap-tag">Blind period</span>
                            <span>
                                <strong>gap</strong> at {entry.gap.at} — no events for{" "}
                                {entry.gap.duration} ({entry.gap.reason}); this window is blind, not
                                quiet.
                            </span>
                        </li>
                    ) : (
                        <EpisodeRow
                            key={entry.episode.id}
                            entry={entry.episode}
                            expanded={expanded === entry.episode.id}
                            onToggle={() =>
                                setExpanded(current =>
                                    current === entry.episode.id ? null : entry.episode.id,
                                )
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
    // §2.3: without a read → destination pair the row would be three dashes, so it says what
    // happened and to what instead (T-179). The exfil row is unchanged.
    const pair = entry.read.class !== "-" || entry.destination.domain !== "-";
    const when = localTime(entry.ts) || entry.at;
    const what = entry.title ?? "-";
    const where = entry.subject ?? "-";
    return (
        <li className="ah-episode">
            <button
                className="ah-episode-row"
                onClick={onToggle}
                data-episode={entry.id}
                aria-expanded={expanded}
                aria-label={
                    pair
                        ? `${when}, ${entry.agent} read ${entry.read.class} ${entry.read.label}, ${entry.destination.bytes_out} bytes to ${entry.destination.domain}, ${entry.tier} severity, score ${entry.score}`
                        : `${when}, ${entry.agent} ${what} at ${where}, ${entry.tier} severity, score ${entry.score}`
                }
            >
                <span className="ah-episode-time">{when}</span>
                <span className="ah-episode-agent">{entry.agent}</span>
                {pair ? (
                    <>
                        <span className="ah-episode-read">
                            {entry.read.class} · {entry.read.label} ·{" "}
                            <code>{entry.read.digest}</code>
                        </span>
                        <span className="ah-episode-dest">
                            → {entry.destination.domain} · {entry.destination.bytes_out} B
                        </span>
                    </>
                ) : (
                    <>
                        <span className="ah-episode-what">{what}</span>
                        <span className="ah-episode-where">
                            <code>{where}</code>
                        </span>
                    </>
                )}
                <span className="ah-episode-tier">
                    {entry.tier} · {entry.score}
                </span>
            </button>
            {expanded && (
                <div className="ah-join">
                    {entry.change ? (
                        // T-189: a config row changed one leaf, so the row shows the key and
                        // old → new. The join it used to print named the incident's ids twice
                        // and said nothing about what changed.
                        <div aria-label="Configuration change">
                            <div className="ah-change-key">
                                <code>{entry.change.key}</code>
                            </div>
                            <div className="ah-change-line ah-change-old" data-change-old>
                                <span className="ah-change-mark" aria-hidden="true">
                                    −
                                </span>
                                <span className="ah-change-text">
                                    {entry.change.old === "" ? "was not set" : entry.change.old}
                                </span>
                            </div>
                            <div className="ah-change-line ah-change-new" data-change-new>
                                <span className="ah-change-mark" aria-hidden="true">
                                    +
                                </span>
                                <span className="ah-change-text">
                                    {entry.change.new === "" ? "removed" : entry.change.new}
                                </span>
                            </div>
                        </div>
                    ) : (
                        <div>
                            read <code>{entry.join.read}</code> → socket{" "}
                            <code>{entry.join.socket}</code> → destination{" "}
                            <code>{entry.join.destination}</code>
                        </div>
                    )}
                    <div className="ah-muted">
                        {entry.change
                            ? "The leaf the sensor recorded: no file contents and no command line."
                            : "Ids only: the join has no file contents and no command line."}
                    </div>
                    {entry.incident_id && onOpenIncident && (
                        <Button
                            variant="quiet"
                            onClick={() => onOpenIncident(entry.incident_id!)}
                        >
                            Open incident
                        </Button>
                    )}
                </div>
            )}
        </li>
    );
}
