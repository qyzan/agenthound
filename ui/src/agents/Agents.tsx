// `docs/desktop.md` §2.2 in the Calm look: inventory grouped by family, one card per install with
// its version, channel, path and the shadow flag. Read-only — nothing here uninstalls or kills an
// agent. A field the daemon did not send says so; `agents.list` carries no running state.

import React, { useEffect, useState } from "react";

import { Pill, SeverityTag } from "../components/primitives";
import { ipcAgents, type AgentRow, type AgentsBackend, type SessionRow } from "./backend";
import "./agents.css";

export interface AgentsProps {
    backend?: AgentsBackend;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

export function Agents({ backend = ipcAgents, revision = 0 }: AgentsProps) {
    const [rows, setRows] = useState<AgentRow[] | null>(null);
    // `null` means the backend could not answer: the screen says so instead of showing an empty
    // list, which would read as "nothing is running" (ADR-0012 §5).
    const [sessions, setSessions] = useState<SessionRow[] | null>(null);
    const [error, setError] = useState<string | null>(null);

    useEffect(() => {
        backend
            .list()
            .then(setRows)
            .catch(problem => setError(String(problem)));
        const listed = backend.sessions ? backend.sessions() : Promise.resolve(null);
        listed
            .then(setSessions)
            .catch(() => setSessions(null));
    }, [backend, revision]);

    const sessionList = (
        <section aria-label="Running sessions" className="ah-agent-family">
            <h2 className="ah-agent-family-title">Running sessions</h2>
            {sessions === null && (
                <p className="ah-muted">Session state not reported by this daemon.</p>
            )}
            {sessions !== null && sessions.length === 0 && (
                <p className="ah-muted">No agent session is running.</p>
            )}
            {sessions !== null && sessions.length > 0 && (
                <ul className="ah-agent-cards">
                    {sessions.map(session => (
                        <li
                            key={session.id}
                            className="ah-agent-card"
                            data-session-mode={session.mode}
                            data-session-pid={session.pid}
                        >
                            <span className="ah-agent-card-name">
                                {session.family || "agent"}
                            </span>
                            {/* `proxied` means agenthound started it — not that it masks anything
                                (ADR-0012 §1). */}
                            <Pill tone={session.mode === "proxied" ? "high" : "neutral"}>
                                {session.mode}
                            </Pill>
                            <code className="ah-agent-path">
                                {session.argv0 ?? `pid ${session.pid}`}
                            </code>
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );

    if (error) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">Agents</h1>
                <p role="alert" className="ah-banner">
                    Agent inventory unavailable: {error}
                </p>
                <p className="ah-muted">No rows are shown rather than an empty machine.</p>
            </div>
        );
    }

    if (!rows) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">Agents</h1>
                <p className="ah-muted">Reading the inventory…</p>
            </div>
        );
    }

    if (rows.length === 0) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">Agents</h1>
                <p className="ah-muted">No agent found on this machine.</p>
                {sessionList}
            </div>
        );
    }

    const families = [...new Set(rows.map(row => row.family))].sort();

    return (
        <div className="ah-agents">
            <h1 className="ah-screen-title">Agents</h1>
            <p className="ah-muted">
                {rows.length} install(s) across {families.length} family(ies)
            </p>
            {sessionList}
            {families.map(family => (
                <section key={family} aria-label={family} className="ah-agent-family">
                    <h2 className="ah-agent-family-title">{family}</h2>
                    <ul className="ah-agent-cards">
                        {rows
                            .filter(row => row.family === family)
                            .map(row => (
                                <li
                                    key={`${row.family}-${row.path}`}
                                    className="ah-agent-card"
                                    data-agent-path={row.path}
                                >
                                    <span className="ah-agent-card-name">{row.family}</span>
                                    <code className="ah-agent-path">{row.path}</code>
                                    <dl className="ah-agent-facts">
                                        <dt>Version</dt>
                                        <dd>{row.version ?? "not reported"}</dd>
                                        <dt>Channel</dt>
                                        <dd>{row.channel ?? "not reported"}</dd>
                                        <dt>Running</dt>
                                        <dd>not reported</dd>
                                    </dl>
                                    {row.shadow && (
                                        <SeverityTag tone="warn" label="Not on your allowlist" />
                                    )}
                                    {!row.shadow && <Pill tone="neutral">Allowlist status not reported</Pill>}
                                </li>
                            ))}
                    </ul>
                </section>
            ))}
        </div>
    );
}
