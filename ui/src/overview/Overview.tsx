// `docs/desktop.md` §2.1 in the Calm look (`docs/design/calm/B-Overview-Dark.html`): one screen that
// answers "am I okay?" in under three seconds. Every string is the daemon's — the verdict and the
// posture are decided there, the incident sentence is its `what_happened` — and a field the daemon
// did not send is named as *not reported* instead of being filled in with the artboard's sample.

import React, { useEffect, useState } from "react";

import type { Screen } from "../app/screens";
import { Button, Card, Pill, SeverityTag, type Tone } from "../components/primitives";
import { groupByFamily, ipcAgents, type AgentsBackend, type AgentRow } from "../agents/backend";
import { ipcDoctor, type DoctorBackend } from "../doctor/backend";
import { ipcIncident, type IncidentBackend } from "../incident/backend";
import type { Status } from "../types.generated";
import "./overview.css";
import { t } from "../i18n/en";

export interface OverviewProps {
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
    status: Status;
    onNavigate: (screen: Screen) => void;
    /** The hero's *See what happened*: open this incident on Activity. */
    onOpenIncident?: (id: string) => void;
    /** Defaults to the daemon; tests pass their own. */
    agents?: AgentsBackend;
    doctor?: DoctorBackend;
    incidents?: IncidentBackend;
}

/** What the hero needs from the newest open incident, or why it has nothing to say. */
type Hero = { id: string; sentence: string; severity: string | null } | { problem: string };

/** A fix `doctor.report` reported, already in words. */
interface Fix {
    title: string;
    value: string;
    why: string;
}

/** The band and score the daemon decided; `null` when it has never scored this machine. */
function parsePosture(posture: string): { band: string; score: number } | null {
    const match = /^([a-z]+)\s+(\d{1,3})$/.exec(posture.trim());
    if (!match) return null;
    return { band: match[1], score: Number(match[2]) };
}

/** §4's severity words, not the detection tier: AI-REL-001 is D2 with severity critical (T-178). */
/** The hero's glyph: a check when all is well, the warning triangle only when something needs a look. */
const HERO_ICON_OK = "M4 12l5 5L20 6";

const SEVERITY_TONE: Record<string, Tone> = {
    critical: "critical",
    high: "high",
    medium: "warn",
    low: "warn",
};

export function Overview({
    revision = 0,
    status,
    onNavigate,
    onOpenIncident,
    agents = ipcAgents,
    doctor = ipcDoctor,
    incidents = ipcIncident,
}: OverviewProps) {
    const [hero, setHero] = useState<Hero | null>(null);
    const [fixes, setFixes] = useState<Fix[] | null>(null);
    const [rows, setRows] = useState<AgentRow[] | null>(null);
    const [agentProblem, setAgentProblem] = useState<string | null>(null);

    // The newest episode that names an incident; its `what_happened` is the sentence §2.1 shows.
    useEffect(() => {
        let cancelled = false;
        incidents
            .timelineQuery()
            .then(async entries => {
                // The newest incident the daemon still counts as open: an acknowledged or snoozed
                // one is not something to ask the user about (§2.1, T-178).
                const newest = entries.find(
                    entry =>
                        entry.kind === "episode" &&
                        entry.episode.incident_id &&
                        entry.episode.open === true,
                );
                if (!newest || newest.kind !== "episode" || !newest.episode.incident_id) {
                    if (!cancelled) setHero({ problem: t("overview.no_open_incident_was_reported") });
                    return;
                }
                const id = newest.episode.incident_id;
                const severity = newest.episode.severity ?? null;
                try {
                    const incident = await incidents.incidentGet(id);
                    if (!cancelled) {
                        setHero({ id, severity, sentence: incident.five_lines.what_happened });
                    }
                } catch {
                    // The id travelled but the record did not: name that, never a sentence of our own.
                    if (!cancelled) {
                        setHero({ id, severity, sentence: t("overview.what_happened_was_not_reported") });
                    }
                }
            })
            .catch(() => {
                if (!cancelled) setHero({ problem: t("overview.the_timeline_did_not_answer") });
            });
        return () => {
            cancelled = true;
        };
    }, [incidents, revision]);

    // §2.1's quick fixes come from `doctor.report`; nothing reported is said, not invented.
    useEffect(() => {
        let cancelled = false;
        doctor
            .report()
            .then(report => {
                if (cancelled) return;
                setFixes(
                    report.degraded
                        .filter(state => state.fix)
                        .slice(0, 3)
                        .map(state => ({
                            title: state.title,
                            value: state.fix!.value,
                            why: state.fix!.why,
                        })),
                );
            })
            .catch(() => {
                if (!cancelled) setFixes([]);
            });
        return () => {
            cancelled = true;
        };
    }, [doctor, revision]);

    useEffect(() => {
        let cancelled = false;
        agents
            .list()
            .then(list => {
                if (!cancelled) setRows(list);
            })
            .catch(() => {
                if (!cancelled) setAgentProblem(t("overview.the_agent_list_did_not_answer"));
            });
        return () => {
            cancelled = true;
        };
    }, [agents, revision]);

    const neverScanned = status.posture.trim() === "unknown";
    const posture = parsePosture(status.posture);
    const incident = hero && "sentence" in hero ? hero : null;
    // Only before the first answer: a re-read keeps the last sentence on screen (T-176).
    const heroText =
        hero === null ? t("overview.asking_the_daemon") : "sentence" in hero ? hero.sentence : hero.problem;
    const tone: Tone = incident
        ? (SEVERITY_TONE[incident.severity ?? ""] ?? "warn")
        : status.gaps.length > 0
          ? "warn"
          : "ok";

    return (
        <div className="ah-overview">
            <section
                aria-label={t("overview.verdict")}
                className={`ah-hero ah-hero-${tone}`}
                data-verdict
            >
                <div className="ah-hero-icon" aria-hidden="true">
                    <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="currentColor">
                        {tone === "ok" ? (
                            <path
                                d={HERO_ICON_OK}
                                strokeWidth="2.5"
                                strokeLinecap="round"
                                strokeLinejoin="round"
                            />
                        ) : (
                            <>
                                <path d="M12 3l9 16H3z" strokeWidth="2" strokeLinejoin="round" />
                                <path d="M12 10v4M12 17.5v.5" strokeWidth="2" strokeLinecap="round" />
                            </>
                        )}
                    </svg>
                </div>
                <div className="ah-hero-body">
                    <SeverityTag
                        tone={tone}
                        label={
                            tone === "ok"
                                ? t("overview.watching")
                                : tone === "critical"
                                  ? t("app.critical")
                                  : t("overview.needs_attention")
                        }
                    />
                    <h1 className="ah-hero-verdict">{status.verdict}</h1>
                    <p className="ah-hero-sentence">{heroText}</p>
                </div>
                {/* A button that does nothing is noise on a calm day: it exists only for an incident, and
                    a coverage gap offers the Doctor instead. */}
                {incident ? (
                    <div className="ah-hero-actions">
                        <Button variant="primary" onClick={() => onOpenIncident?.(incident.id)}>
                            {t("overview.see_what_happened")}</Button>
                        <span className="ah-hero-count">{t("overview.incident")}{incident.id}</span>
                    </div>
                ) : tone === "warn" ? (
                    <div className="ah-hero-actions">
                        <Button variant="secondary" onClick={() => onNavigate("doctor")}>
                            {t("overview.open_doctor")}</Button>
                    </div>
                ) : null}
            </section>

            <div className="ah-overview-grid">
                <Card title={t("overview.setup_score")}>
                    <div className="ah-posture">
                        {posture ? (
                            <svg
                                role="img"
                                aria-label={t("overview.setup_score_score_of_100_band", {
                                    score: posture.score,
                                    band: posture.band,
                                })}
                                width="96"
                                height="96"
                                viewBox="0 0 36 36"
                            >
                                <circle
                                    cx="18"
                                    cy="18"
                                    r="15.5"
                                    fill="none"
                                    strokeWidth="3.5"
                                    style={{ stroke: "var(--ah-border)" }}
                                />
                                <circle
                                    cx="18"
                                    cy="18"
                                    r="15.5"
                                    fill="none"
                                    strokeWidth="3.5"
                                    strokeLinecap="round"
                                    strokeDasharray={`${(97.4 * posture.score) / 100} 97.4`}
                                    transform="rotate(-90 18 18)"
                                    style={{ stroke: "var(--ah-link)" }}
                                />
                                <text
                                    x="18"
                                    y="19"
                                    textAnchor="middle"
                                    fontWeight="800"
                                    fontSize="9"
                                    fill="currentColor"
                                >
                                    {posture.score}
                                </text>
                                <text
                                    x="18"
                                    y="25"
                                    textAnchor="middle"
                                    fontSize="4"
                                    fill="currentColor"
                                >
                                    {t("overview.out_of_100")}
                                </text>
                            </svg>
                        ) : (
                            <p className="ah-muted">{t("overview.not_reported")}</p>
                        )}
                        <div>
                            <h3 className="ah-posture-band">
                                {posture
                                    ? t("overview.score_band", { band: posture.band })
                                    : t("overview.no_score_was_reported")}
                            </h3>
                            <p className="ah-muted">
                                {t("overview.how_exposed_your_agents_are_by_how_they_are_configured_before_anything_h")}</p>
                            {posture && (
                                <p className="ah-muted">
                                    {t("overview.score_scale", { score: posture.score })}
                                </p>
                            )}
                        </div>
                    </div>
                    <h4 className="ah-subheading">{t("overview.quick_fixes")}</h4>
                    {fixes === null ? (
                        <p className="ah-muted">{t("overview.asking_the_daemon")}</p>
                    ) : fixes.length === 0 ? (
                        <p className="ah-muted">{t("overview.no_fix_was_reported")}</p>
                    ) : (
                        <ul className="ah-fix-list" data-fixes>
                            {fixes.map(fix => (
                                <li key={fix.value} className="ah-fix">
                                    <span className="ah-fix-value">
                                        <code>{fix.value}</code>
                                    </span>
                                    <span className="ah-fix-body">
                                        <span>{fix.title}</span>
                                        <span className="ah-muted">{fix.why}</span>
                                    </span>
                                </li>
                            ))}
                        </ul>
                    )}
                    <Button variant="secondary" onClick={() => onNavigate("doctor")}>
                        {t("overview.open_doctor")}</Button>
                </Card>

                <Card title={t("overview.your_agents")}>
                    {agentProblem ? (
                        <p className="ah-muted">{agentProblem}</p>
                    ) : rows === null ? (
                        <p className="ah-muted">{t("overview.asking_the_daemon")}</p>
                    ) : rows.length === 0 ? (
                        <p className="ah-muted">{t("overview.no_agent_was_reported_on_this_machine")}</p>
                    ) : (
                        <ul className="ah-agent-list" data-agents>
                            {groupByFamily(rows).map(group => (
                                <li key={group.family || group.installs[0].path} className="ah-agent" data-family={group.family}>
                                    <span className="ah-agent-name">{group.family || t("agents.agent")}</span>
                                    {group.version && <span className="ah-muted">{group.version}</span>}
                                    {group.running === true && (
                                        <Pill tone="ok">
                                            {group.pids.length > 0
                                                ? t("agents.running_pids", { pids: group.pids.join(", ") })
                                                : t("agents.running_now")}
                                        </Pill>
                                    )}
                                    {group.running === false && <Pill tone="neutral">{t("agents.not_running")}</Pill>}
                                    {group.shadow && <SeverityTag tone="warn" label={t("agents.not_on_your_allowlist")} />}
                                    <details className="ah-agent-installs">
                                        <summary>
                                            {group.installs.length === 1
                                                ? t("agents.install_one")
                                                : t("agents.install_many", { count: group.installs.length })}
                                        </summary>
                                        <ul>
                                            {group.installs.map(install => (
                                                <li key={install.path}>
                                                    <code className="ah-agent-path">{install.path}</code>
                                                    {install.channel ? t("overview.channel", { channel: install.channel }) : ""}
                                                </li>
                                            ))}
                                        </ul>
                                    </details>
                                </li>
                            ))}
                        </ul>
                    )}
                </Card>
            </div>

            <Card className="ah-coverage">
                <p className="ah-coverage-line">
                    <strong>{t("overview.coverage")}</strong>{" "}
                    {status.gaps.length === 0
                        ? t("overview.no_gap_reported")
                        : t("overview.count_gap_s_gaps", {
                              count: status.gaps.length,
                              gaps: status.gaps.join(", "),
                          })}
                    {status.sensors.length === 0
                        ? t("overview.no_sensor_reported_itself_running")
                        : t("overview.sensors_reporting_sensors", {
                              sensors: status.sensors.join(", "),
                          })}
                </p>
                {status.gaps.length > 0 && <Pill tone="warn">{t("overview.coverage_incomplete")}</Pill>}
                <Button variant="quiet" onClick={() => onNavigate("timeline")}>
                    {t("overview.open_activity")}</Button>
            </Card>

            {neverScanned && (
                <Card title={t("overview.this_machine_has_never_been_scanned")} className="ah-first-run">
                    <p className="ah-muted">
                        {t("overview.coverage_is_unknown_not_clean_the_first_run_setup_runs_the_initial_scan")}</p>
                    <Button variant="primary" onClick={() => onNavigate("setup")}>
                        {t("overview.run_first_run_setup")}</Button>
                </Card>
            )}
        </div>
    );
}
