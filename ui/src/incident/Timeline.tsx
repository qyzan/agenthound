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
import { groupByFamily, ipcAgents, type AgentsBackend } from "../agents/backend";
import { ipcIncident, type IncidentBackend } from "./backend";
import type { Episode, TimelineEntry } from "./types";
import "./timeline.css";
import { t } from "../i18n/en";

export interface TimelineProps {
    backend?: IncidentBackend;
    onOpenIncident?: (id: string) => void;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
    /** Only for the empty state: how many agent families are being watched. Defaults to the daemon. */
    agents?: AgentsBackend;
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
    agents = ipcAgents,
}: TimelineProps) {
    const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
    const [error, setError] = useState<string | null>(null);
    const [expanded, setExpanded] = useState<string | null>(null);
    // `null` until the daemon answers, and again if it cannot: the empty state then says only what
    // it knows (T-283).
    const [watched, setWatched] = useState<number | null>(null);

    useEffect(() => {
        let cancelled = false;
        agents
            .list()
            .then(rows => {
                if (!cancelled) setWatched(groupByFamily(rows).length);
            })
            .catch(() => {
                if (!cancelled) setWatched(null);
            });
        return () => {
            cancelled = true;
        };
    }, [agents, revision]);

    useEffect(() => {
        backend
            .timelineQuery()
            .then(setEntries)
            .catch(problem => setError(String(problem)));
    }, [backend, revision]);

    if (error) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">{t("timeline.activity")}</h1>
                <p role="alert" className="ah-banner">
                    {t("timeline.activity_unavailable")}{error}
                </p>
                <p className="ah-muted">{t("timeline.no_rows_are_shown_rather_than_a_made_up_quiet_period")}</p>
            </div>
        );
    }

    if (!entries) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">{t("timeline.activity")}</h1>
                <p className="ah-muted">{t("timeline.loading_episodes")}</p>
            </div>
        );
    }

    if (entries.length === 0) {
        return (
            <div className="ah-activity">
                <h1 className="ah-screen-title">{t("timeline.activity")}</h1>
                <p className="ah-muted">
                    {watched === null
                        ? t("timeline.nothing_recorded_yet")
                        : watched === 0
                          ? t("timeline.no_agents_to_watch")
                          : watched === 1
                            ? t("timeline.watching_agents_one")
                            : t("timeline.watching_agents_many", { count: watched })}
                </p>
            </div>
        );
    }

    return (
        <div className="ah-activity">
            <h1 className="ah-screen-title">{t("timeline.activity")}</h1>
            <ol className="ah-activity-list">
                {entries.map((entry, index) =>
                    entry.kind === "gap" ? (
                        <li key={`gap-${index}`} role="note" className="ah-gap">
                            <span className="ah-gap-tag">{t("timeline.blind_period")}</span>
                            <span>
                                <strong>{t("timeline.gap")}</strong> {t("timeline.at")}{entry.gap.at} {t("timeline.no_events_for")}{" "}
                                {entry.gap.duration} ({entry.gap.reason}{t("timeline.this_window_is_blind_not_quiet")}</span>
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
    // T-264: a row with no destination (a stranger's read, CRED-002) draws no arrow and no
    // "0 B to -", so its announcement names the read and the rule only.
    const sent = entry.destination.domain !== "-";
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
                    pair && !sent
                        ? t("timeline.when_agent_read_class_label_tier_severity_score_score", {
                          when,
                          agent: entry.agent,
                          class: entry.read.class,
                          label: entry.read.label,
                          tier: entry.tier,
                          score: entry.score,
                      })
                        : pair
                        ? t("timeline.when_agent_read_class_label_bytes_bytes_to_domain_tier_severity_score_sc", {
                          when,
                          agent: entry.agent,
                          class: entry.read.class,
                          label: entry.read.label,
                          bytes: entry.destination.bytes_out,
                          domain: entry.destination.domain,
                          tier: entry.tier,
                          score: entry.score,
                      })
                        : t("timeline.when_agent_what_at_where_tier_severity_score_score", {
                          when,
                          agent: entry.agent,
                          what,
                          where,
                          tier: entry.tier,
                          score: entry.score,
                      })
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
                        {sent ? (
                            <span className="ah-episode-dest">
                                → {entry.destination.domain} · {entry.destination.bytes_out} {t("timeline.b")}</span>
                        ) : null}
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
                        <div aria-label={t("timeline.configuration_change")}>
                            <div className="ah-change-key">
                                <code>{entry.change.key}</code>
                            </div>
                            {entry.change.changed ? (
                                // A credential file's change carries no values (T-243): the row
                                // says the key and that it changed, never −/+ tokens.
                                <div className="ah-change-line" data-change-changed>
                                    <span className="ah-change-text">{t("timeline.changed")}</span>
                                </div>
                            ) : (
                                <>
                                    <div className="ah-change-line ah-change-old" data-change-old>
                                        <span className="ah-change-mark" aria-hidden="true">
                                            −
                                        </span>
                                        <span className="ah-change-text">
                                            {entry.change.old === "" ? t("timeline.was_not_set") : entry.change.old}
                                        </span>
                                    </div>
                                    <div className="ah-change-line ah-change-new" data-change-new>
                                        <span className="ah-change-mark" aria-hidden="true">
                                            +
                                        </span>
                                        <span className="ah-change-text">
                                            {entry.change.new === "" ? t("timeline.removed") : entry.change.new}
                                        </span>
                                    </div>
                                </>
                            )}
                        </div>
                    ) : (
                        <div>
                            {t("timeline.read")}<code>{entry.join.read}</code> {t("timeline.socket")}{" "}
                            <code>{entry.join.socket}</code> {t("timeline.destination")}{" "}
                            <code>{entry.join.destination}</code>
                        </div>
                    )}
                    <div className="ah-muted">
                        {entry.change
                            ? t("timeline.the_leaf_the_sensor_recorded_no_file_contents_and_no_command_line")
                            : t("timeline.ids_only_the_join_has_no_file_contents_and_no_command_line")}
                    </div>
                    {entry.incident_id && onOpenIncident && (
                        <Button
                            variant="quiet"
                            onClick={() => onOpenIncident(entry.incident_id!)}
                        >
                            {t("timeline.open_incident")}</Button>
                    )}
                </div>
            )}
        </li>
    );
}
