// `docs/desktop.md` §2.1 in the Calm look (`docs/design/calm/B-Overview-Dark.html`): one screen that
// answers "am I okay?" in under three seconds. Every string is the daemon's — the verdict and the
// posture are decided there, the incident sentence is its `what_happened` — and a field the daemon
// did not send is named as *not reported* instead of being filled in with the artboard's sample.

import React, { useEffect, useState } from "react";

import type { Screen } from "../app/screens";
import { Button, Card, Pill, SeverityTag, type Tone } from "../components/primitives";
import { ipcAgents, type AgentsBackend, type AgentRow } from "../agents/backend";
import { ipcDoctor, type DoctorBackend } from "../doctor/backend";
import { ipcIncident, type IncidentBackend } from "../incident/backend";
import type { Status } from "../types.generated";
import "./overview.css";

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
                    if (!cancelled) setHero({ problem: "No open incident was reported." });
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
                        setHero({ id, severity, sentence: "What happened was not reported." });
                    }
                }
            })
            .catch(() => {
                if (!cancelled) setHero({ problem: "The timeline did not answer." });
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
                if (!cancelled) setAgentProblem("The agent list did not answer.");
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
        hero === null ? "Asking the daemon…" : "sentence" in hero ? hero.sentence : hero.problem;
    const tone: Tone = incident
        ? (SEVERITY_TONE[incident.severity ?? ""] ?? "warn")
        : status.gaps.length > 0
          ? "warn"
          : "ok";

    return (
        <div className="ah-overview">
            <section
                aria-label="Verdict"
                className={`ah-hero ah-hero-${tone}`}
                data-verdict
            >
                <div className="ah-hero-icon" aria-hidden="true">
                    <svg width="28" height="28" viewBox="0 0 24 24" fill="none" stroke="currentColor">
                        <path d="M12 3l9 16H3z" strokeWidth="2" strokeLinejoin="round" />
                        <path d="M12 10v4M12 17.5v.5" strokeWidth="2" strokeLinecap="round" />
                    </svg>
                </div>
                <div className="ah-hero-body">
                    <SeverityTag
                        tone={tone}
                        label={
                            tone === "ok" ? "Watching" : tone === "critical" ? "Critical" : "Needs attention"
                        }
                    />
                    <h1 className="ah-hero-verdict">{status.verdict}</h1>
                    <p className="ah-hero-sentence">{heroText}</p>
                </div>
                <div className="ah-hero-actions">
                    <Button
                        variant="primary"
                        disabled={!incident}
                        onClick={() => incident && onOpenIncident?.(incident.id)}
                    >
                        See what happened
                    </Button>
                    {incident && (
                        <span className="ah-hero-count">Incident {incident.id}</span>
                    )}
                </div>
            </section>

            <div className="ah-overview-grid">
                <Card title="Setup score">
                    <div className="ah-posture">
                        {posture ? (
                            <svg
                                role="img"
                                aria-label={`Setup score ${posture.score} of 100, ${posture.band}`}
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
                                    y="21"
                                    textAnchor="middle"
                                    fontWeight="800"
                                    fontSize="9"
                                    fill="currentColor"
                                >
                                    {posture.score}
                                </text>
                            </svg>
                        ) : (
                            <p className="ah-muted">Not reported</p>
                        )}
                        <div>
                            <h3 className="ah-posture-band">
                                {posture ? `Score: ${posture.band}` : "No score was reported"}
                            </h3>
                            <p className="ah-muted">
                                How exposed your agents are by how they are configured, before anything
                                happens.
                            </p>
                            <p className="ah-muted">Daemon posture: {status.posture}</p>
                        </div>
                    </div>
                    <h4 className="ah-subheading">Quick fixes</h4>
                    {fixes === null ? (
                        <p className="ah-muted">Asking the daemon…</p>
                    ) : fixes.length === 0 ? (
                        <p className="ah-muted">No fix was reported.</p>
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
                        Open Doctor
                    </Button>
                </Card>

                <Card title="Your agents">
                    {agentProblem ? (
                        <p className="ah-muted">{agentProblem}</p>
                    ) : rows === null ? (
                        <p className="ah-muted">Asking the daemon…</p>
                    ) : rows.length === 0 ? (
                        <p className="ah-muted">No agent was reported on this machine.</p>
                    ) : (
                        <ul className="ah-agent-list" data-agents>
                            {rows.map(row => (
                                <li key={`${row.family}:${row.path}`} className="ah-agent">
                                    <span className="ah-agent-name">{row.family}</span>
                                    <span className="ah-muted">
                                        {row.version ?? "Version not reported"}
                                        {row.channel ? ` · ${row.channel}` : ""}
                                    </span>
                                    {row.shadow && <SeverityTag tone="warn" label="Not on your allowlist" />}
                                    <span className="ah-muted">Running state not reported</span>
                                </li>
                            ))}
                        </ul>
                    )}
                </Card>
            </div>

            <Card className="ah-coverage">
                <p className="ah-coverage-line">
                    <strong>Coverage:</strong>{" "}
                    {status.gaps.length === 0
                        ? "No gap reported."
                        : `${status.gaps.length} gap(s) — ${status.gaps.join(", ")}`}
                    {status.sensors.length === 0
                        ? " No sensor reported itself running."
                        : ` Sensors reporting: ${status.sensors.join(", ")}.`}
                </p>
                {status.gaps.length > 0 && <Pill tone="warn">Coverage incomplete</Pill>}
                <Button variant="quiet" onClick={() => onNavigate("timeline")}>
                    Open Activity
                </Button>
            </Card>

            {neverScanned && (
                <Card title="This machine has never been scanned" className="ah-first-run">
                    <p className="ah-muted">
                        Coverage is unknown, not clean. The first-run setup runs the initial scan and
                        picks an alert channel; until it finishes, the verdict stays incomplete.
                    </p>
                    <Button variant="primary" onClick={() => onNavigate("setup")}>
                        Run first-run setup
                    </Button>
                </Card>
            )}
        </div>
    );
}
