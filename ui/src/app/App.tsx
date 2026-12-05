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
    daemonStatus,
    startMonitoring as ipcStartMonitoring,
    type DaemonState,
} from "../ipc_client";
import { subscribeDeepLinks } from "./deepLinks";
import { DaemonNotice } from "./DaemonNotice";
import { Overview } from "../overview/Overview";
import { NAV, targetForLink, type Screen } from "./screens";

export interface AppProps {
    /** Defaults to `status.get` through the shell; tests pass their own. */
    loadStatus?: () => Promise<DaemonState>;
    /** Defaults to the shell command that runs `agenthoundd`. */
    startMonitoring?: () => Promise<DaemonState>;
    /** Defaults to the `agenthound://deep-link` listener; tests pass their own. */
    subscribeDeepLink?: (handler: (url: string) => void) => () => void;
    /** Defaults to the real socket; tests pass their own. */
    backend?: IncidentBackend;
}

export function App({
    loadStatus = daemonStatus,
    startMonitoring = ipcStartMonitoring,
    subscribeDeepLink = subscribeDeepLinks,
    backend = ipcIncident,
}: AppProps) {
    const [state, setState] = useState<DaemonState | null>(null);
    const [screen, setScreen] = useState<Screen>("overview");
    // Which incident the timeline screen shows; `null` is the timeline itself (§2.3–2.4).
    const [incidentId, setIncidentId] = useState<string | null>(null);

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
