// The window's root (`docs/desktop.md` §2): one nav, one screen at a time, and the §8 notice when
// the daemon is not there. Every screen below the nav keeps its own honest error state, so a
// daemon that answers `unknown method` shows as unavailable instead of as empty data.

import React, { useEffect, useState } from "react";

import { Agents } from "../agents/Agents";
import { Doctor } from "../doctor/Doctor";
import { Timeline } from "../incident/Timeline";
import { Incident } from "../incident/Incident";
import { ipcIncident, type IncidentBackend } from "../incident/backend";
import { Settings } from "../settings/Settings";
import { parseDeepLink } from "../tray/deepLink";
import { Wizard } from "../wizard/Wizard";
import {
    daemonRequest,
    daemonStatus,
    startMonitoring as ipcStartMonitoring,
    type DaemonState,
} from "../ipc_client";
import { subscribeDeepLinks } from "./deepLinks";
import { DaemonNotice } from "./DaemonNotice";
import { Overview } from "../overview/Overview";
import { NAV, targetForLink, type Screen } from "./screens";
import {
    badgeCount,
    incidentsFromTiers,
    isPaused,
    pauseUntil,
    trayAction,
    trayTooltip,
    trayTone,
    type OpenIncident,
    type TrayFacts,
} from "../tray/model";
import { focusWindow, quitApp, setTrayState, subscribeTrayMenus } from "../tray/shell";

export interface AppProps {
    /** Defaults to `status.get` through the shell; tests pass their own. */
    loadStatus?: () => Promise<DaemonState>;
    /** Defaults to the shell command that runs `agenthoundd`. */
    startMonitoring?: () => Promise<DaemonState>;
    /** Defaults to the `agenthound://deep-link` listener; tests pass their own. */
    subscribeDeepLink?: (handler: (url: string) => void) => () => void;
    /** Defaults to the real socket; tests pass their own. */
    backend?: IncidentBackend;
    /** Defaults to the shell's `agenthound://tray` listener; tests pass their own. */
    subscribeTray?: (handler: (menuId: string) => void) => () => void;
}

export function App({
    loadStatus = daemonStatus,
    startMonitoring = ipcStartMonitoring,
    subscribeDeepLink = subscribeDeepLinks,
    backend = ipcIncident,
    subscribeTray = subscribeTrayMenus,
}: AppProps) {
    const [state, setState] = useState<DaemonState | null>(null);
    const [screen, setScreen] = useState<Screen>("overview");
    // Which incident the timeline screen shows; `null` is the timeline itself (§2.3–2.4).
    const [incidentId, setIncidentId] = useState<string | null>(null);
    // §4: both a pause and a snooze carry their end time, so the icon can show them and they
    // resume themselves; neither is a permanent silence.
    const [pausedUntil, setPausedUntil] = useState<number | null>(null);
    const [snoozedUntil, setSnoozedUntil] = useState<number | null>(null);
    const [quitNotice, setQuitNotice] = useState<string | null>(null);
    const [incidents, setIncidents] = useState<OpenIncident[]>([]);
    const [now, setNow] = useState(() => Date.now());

    // The icon's clock: a pause must visibly count down without a daemon round trip.
    useEffect(() => {
        const tick = window.setInterval(() => setNow(Date.now()), 30_000);
        return () => window.clearInterval(tick);
    }, []);

    // The badge's input: the timeline's episodes name their incident and its tier.
    useEffect(() => {
        backend
            .timelineQuery()
            .then(entries =>
                setIncidents(
                    incidentsFromTiers(
                        entries.flatMap(entry =>
                            entry.kind === "episode" && entry.episode.incident_id
                                ? [entry.episode.tier]
                                : [],
                        ),
                    ),
                ),
            )
            // A timeline that cannot answer leaves the badge empty rather than inventing one.
            .catch(() => setIncidents([]));
    }, [backend]);

    const goTo = (next: Screen) => {
        setIncidentId(null);
        setScreen(next);
    };

    const refresh = async () => {
        setState(await loadStatus());
    };

    useEffect(() => {
        let cancelled = false;
        loadStatus().then(next => {
            if (!cancelled) setState(next);
        });
        return () => {
            cancelled = true;
        };
    }, [loadStatus]);

    useEffect(
        () =>
            subscribeDeepLink(url => {
                const result = parseDeepLink(url);
                // A link this build does not understand changes nothing: guessing a screen would
                // be worse than ignoring the link.
                if (result.ok) {
                    const target = targetForLink(result.link);
                    setScreen(target.screen);
                    setIncidentId(target.incident ?? null);
                }
            }),
        [subscribeDeepLink],
    );

    // §4: the menu says what it does; `tray/model.ts` is the only place that decides, so the
    // native menu and the window cannot drift.
    useEffect(
        () =>
            subscribeTray(menuId => {
                const action = trayAction(menuId);
                // An id this build does not know changes nothing: acting on a guess would be a
                // silent action the user did not pick.
                if (!action) return;
                switch (action.kind) {
                    case "open":
                        void focusWindow();
                        break;
                    case "snooze":
                        setSnoozedUntil(pauseUntil(Date.now(), action.minutes));
                        break;
                    case "pause":
                        setPausedUntil(pauseUntil(Date.now(), action.minutes));
                        break;
                    case "cut":
                        // §3's Advanced row: `alerts.no_egress`, the same setting as `--no-egress`.
                        void daemonRequest("settings.set", {
                            key: action.key,
                            value: action.value,
                        }).catch(() => {});
                        break;
                    case "quit":
                        setQuitNotice(action.confirmation);
                        void quitApp();
                        break;
                }
            }),
        [subscribeTray],
    );

    const live = state !== null && state.state === "live" ? state : null;
    const facts: TrayFacts = {
        degradedSensors: live ? live.gaps.length : 0,
        failingSinks: 0,
        openCritical: incidents.filter(incident => incident.severity === "critical").length,
        pausedUntil,
        now,
    };
    const tone = trayTone(facts);
    const badge = badgeCount(incidents);
    useEffect(() => {
        void setTrayState({ tone, badge, tooltip: trayTooltip(tone, badge) });
    }, [tone, badge]);

    if (state === null) {
        return (
            <div style={{ padding: "3rem 2rem", fontFamily: "system-ui" }} role="status">
                Asking the daemon…
            </div>
        );
    }

    if (state.state === "degraded") {
        return (
            <DaemonNotice
                reason={state.reason}
                onRecheck={async () => {
                    const next = await loadStatus();
                    setState(next);
                }}
                onStart={async () => {
                    const next = await startMonitoring();
                    setState(next);
                }}
            />
        );
    }

    return (
        <div style={{ display: "flex", minHeight: "100vh", fontFamily: "system-ui" }}>
            <nav aria-label="Screens" style={sidebar}>
                <div style={brand}>agenthound</div>
                <div style={trayLine} aria-label="Tray">
                    <span role="img" aria-label={`tray: ${tone}`} data-tone={tone}>
                        ●
                    </span>{" "}
                    {isPaused(pausedUntil, now)
                        ? `Paused — ${Math.round(((pausedUntil ?? 0) - now) / 60_000)} min left`
                        : isPaused(snoozedUntil, now)
                          ? `Snoozed — ${Math.round(((snoozedUntil ?? 0) - now) / 60_000)} min left`
                          : "watching"}
                    {badge > 0 ? ` · ${badge} open` : ""}
                </div>
                <ul style={{ listStyle: "none", padding: 0, margin: 0 }}>
                    {NAV.map(item => (
                        <li key={item.screen}>
                            <button
                                onClick={() => goTo(item.screen)}
                                aria-current={screen === item.screen ? "page" : undefined}
                                style={navButton(screen === item.screen)}
                            >
                                {item.label}
                            </button>
                        </li>
                    ))}
                </ul>
                <button onClick={() => void refresh()} style={refreshButton}>
                    Refresh
                </button>
            </nav>
            <main style={{ flex: 1, minWidth: 0 }}>
                {quitNotice && (
                    <p role="status" style={quitNoticeStyle}>
                        {quitNotice}
                    </p>
                )}
                {screen === "overview" && <Overview status={state} onNavigate={setScreen} />}
                {screen === "agents" && <Agents />}
                {screen === "timeline" &&
                    (incidentId ? (
                        <Incident
                            id={incidentId}
                            backend={backend}
                            onBack={() => setIncidentId(null)}
                        />
                    ) : (
                        <Timeline backend={backend} onOpenIncident={setIncidentId} />
                    ))}
                {screen === "settings" && <Settings />}
                {screen === "doctor" && <Doctor />}
                {screen === "setup" && <Wizard onComplete={() => goTo("overview")} />}
            </main>
        </div>
    );
}

const sidebar: React.CSSProperties = {
    width: "11rem",
    flexShrink: 0,
    borderRight: "1px solid #e9ecef",
    padding: "1rem 0.75rem",
    background: "#fbfbfc",
};
const brand: React.CSSProperties = { fontWeight: 700, marginBottom: "1rem", fontSize: "0.95rem" };
const trayLine: React.CSSProperties = { fontSize: "0.75rem", color: "#555", marginBottom: "0.75rem" };
const quitNoticeStyle: React.CSSProperties = {
    margin: 0,
    padding: "0.5rem 1rem",
    background: "#fff3cd",
    fontSize: "0.85rem",
};
const navButton = (active: boolean): React.CSSProperties => ({
    width: "100%",
    textAlign: "left",
    padding: "0.35rem 0.5rem",
    marginBottom: "0.15rem",
    border: "none",
    borderRadius: "0.25rem",
    background: active ? "#e7f1ff" : "none",
    fontWeight: active ? 600 : 400,
    cursor: "pointer",
});
const refreshButton: React.CSSProperties = {
    marginTop: "1rem",
    width: "100%",
    padding: "0.35rem 0.5rem",
    cursor: "pointer",
};
