// `docs/desktop.md` §2.2 in the Calm look: inventory grouped by family, one card per install with
// its version, channel, path and the shadow flag. Read-only — nothing here uninstalls or kills an
// agent. A field the daemon did not send says so; `agents.list` carries no running state.

import React, { useEffect, useState } from "react";

import { Pill, SeverityTag } from "../components/primitives";
import { groupByFamily, ipcAgents, type AgentRow, type AgentsBackend, type SessionRow } from "./backend";
import "./agents.css";
import { t } from "../i18n/en";

export interface AgentsProps {
    backend?: AgentsBackend;
    /** Bumped by every event batch: the screen re-reads in place (T-176). */
    revision?: number;
}

/** How long a session has run, in the shortest honest words: "under a minute", "5m", "2h 5m". */
export function runningFor(startedAt: number, now: number = Date.now() / 1000): string {
    const minutes = Math.max(0, Math.floor((now - startedAt) / 60));
    if (minutes < 1) return t("agents.span_under_a_minute");
    if (minutes < 60) return t("agents.span_m", { m: minutes });
    const hours = Math.floor(minutes / 60);
    if (hours < 24) return t("agents.span_hm", { h: hours, m: minutes % 60 });
    return t("agents.span_dh", { d: Math.floor(hours / 24), h: hours % 24 });
}

/** Flags that mean the process is a service with no window: `codex app-server`, `x daemon`,
 * `--type=utility`. Only the arguments after the program are looked at. */
export function isBackgroundService(cmdline: string[] | undefined): boolean {
    return (cmdline ?? [])
        .slice(1)
        .some(arg => arg === "app-server" || arg === "daemon" || arg === "server" || arg.startsWith("--type="));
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
        <section aria-label={t("agents.running_sessions")} className="ah-agent-family">
            <h2 className="ah-agent-family-title">{t("agents.running_sessions")}</h2>
            {sessions === null && (
                <p className="ah-muted">{t("agents.session_state_not_reported_by_this_daemon")}</p>
            )}
            {sessions !== null && sessions.length === 0 && (
                <p className="ah-muted">{t("agents.no_agent_session_is_running")}</p>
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
                                {session.family || t("agents.agent")}
                            </span>
                            <dl className="ah-agent-facts">
                                <dt>{t("agents.pid")}</dt>
                                <dd>{session.pid}</dd>
                                <dt>{t("agents.running_for")}</dt>
                                <dd>{runningFor(session.started_at)}</dd>
                                {session.children !== undefined && (
                                    <>
                                        <dt>{t("agents.child_processes")}</dt>
                                        <dd>{session.children}</dd>
                                    </>
                                )}
                            </dl>
                            {/* `proxied` means agenthound started it (ADR-0012 §1). A session it only
                                saw is the ordinary case and carries no chip. */}
                            {session.mode === "proxied" && (
                                <span title={t("agents.started_by_agenthound_hint")}>
                                    <Pill tone="neutral">{t("agents.started_by_agenthound")}</Pill>
                                </span>
                            )}
                            {session.cmdline && session.cmdline.length > 0 && (
                                <code className="ah-agent-path" data-testid="session-command">
                                    {session.cmdline.join(" ")}
                                </code>
                            )}
                            {isBackgroundService(session.cmdline) && (
                                <span title={t("agents.background_service_hint")}>
                                    <Pill tone="warn">{t("agents.background_service")}</Pill>
                                </span>
                            )}
                            {session.argv0 && <code className="ah-agent-path">{session.argv0}</code>}
                        </li>
                    ))}
                </ul>
            )}
        </section>
    );

    if (error) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">{t("agents.agents")}</h1>
                <p role="alert" className="ah-banner">
                    {t("agents.agent_inventory_unavailable")}{error}
                </p>
                <p className="ah-muted">{t("agents.no_rows_are_shown_rather_than_an_empty_machine")}</p>
            </div>
        );
    }

    if (!rows) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">{t("agents.agents")}</h1>
                <p className="ah-muted">{t("agents.reading_the_inventory")}</p>
            </div>
        );
    }

    if (rows.length === 0) {
        return (
            <div className="ah-agents">
                <h1 className="ah-screen-title">{t("agents.agents")}</h1>
                <p className="ah-muted">{t("agents.no_agent_found_on_this_machine")}</p>
                {sessionList}
            </div>
        );
    }

    const groups = groupByFamily(rows);

    return (
        <div className="ah-agents">
            <h1 className="ah-screen-title">{t("agents.agents")}</h1>
            <p className="ah-muted">
                {rows.length} {t("agents.install_s_across")}{groups.length} {t("agents.family_ies")}</p>
            {sessionList}
            <section aria-label={t("agents.installed")} className="ah-agent-family">
                <h2 className="ah-agent-family-title">{t("agents.installed")}</h2>
                <ul className="ah-agent-cards">
                    {groups.map(group => (
                        <li
                            key={group.family || group.installs[0].path}
                            className="ah-agent-card"
                            data-agent-family={group.family}
                        >
                            <h3 className="ah-agent-card-name">{group.family || t("agents.agent")}</h3>
                            <div className="ah-agent-badges">
                                {group.running === true && (
                                    <Pill tone="ok">
                                        {group.pids.length > 0
                                            ? t("agents.running_pids", { pids: group.pids.join(", ") })
                                            : t("agents.running_now")}
                                    </Pill>
                                )}
                                {group.running === false && <Pill tone="neutral">{t("agents.not_running")}</Pill>}
                                {group.shadow && <SeverityTag tone="warn" label={t("agents.not_on_your_allowlist")} />}
                            </div>
                            {group.version && (
                                <dl className="ah-agent-facts">
                                    <dt>{t("agents.version")}</dt>
                                    <dd>{group.version}</dd>
                                </dl>
                            )}
                            <ul className="ah-agent-installs-list">
                                {group.installs.map(install => (
                                    <li key={install.path} data-agent-path={install.path}>
                                        <code className="ah-agent-path">{install.path}</code>
                                        {install.channel && (
                                            <span className="ah-muted">{install.channel}</span>
                                        )}
                                    </li>
                                ))}
                            </ul>
                        </li>
                    ))}
                </ul>
            </section>
        </div>
    );
}
