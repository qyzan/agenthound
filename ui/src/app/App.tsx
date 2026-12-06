// The window's root (`docs/desktop.md` §2): one nav, one screen at a time, and the §8 notice when
// the daemon is not there. Every screen below the nav keeps its own honest error state, so a
// daemon that answers `unknown method` shows as unavailable instead of as empty data.

import React, { useEffect, useReducer, useRef, useState } from "react";

import { Agents } from "../agents/Agents";
import { Doctor } from "../doctor/Doctor";
import { Timeline } from "../incident/Timeline";
import { Incident } from "../incident/Incident";
import { ipcIncident, type IncidentBackend } from "../incident/backend";
import { Settings } from "../settings/Settings";
import { parseDeepLink } from "../tray/deepLink";
import {
    FREEZE_AFTER_MS,
    initialLifecycle,
    reduceLifecycle,
    subscriptionActive,
    type Lifecycle,
    type LifecycleEvent,
} from "../tray/lifecycle";
import { Wizard } from "../wizard/Wizard";
import {
    daemonRequest,
    daemonStatus,
    loadLocaleChoice,
    startMonitoring as ipcStartMonitoring,
    type DaemonState,
} from "../ipc_client";
import { subscribeDeepLinks } from "./deepLinks";
import { DaemonNotice } from "./DaemonNotice";
import { Button, Pill } from "../components/primitives";
import { ipcSettings, type SettingsBackend } from "../settings/backend";
import type { ThemeName } from "../theme/tokens";
import "./shell.css";
import { ResizeEdges, WindowControls } from "./WindowControls";

/** Simple line icons for the sidebar (one 24x24 path each). */
const NAV_ICONS: Record<string, string> = {
    overview: "M3 11l9-8 9 8M5 10v10h5v-6h4v6h5V10",
    timeline: "M3 12h4l3-8 4 16 3-8h4",
    agents: "M4 6h16v10H4zM8 20h8M12 16v4",
    doctor: "M12 21s-8-5-8-11a4.5 4.5 0 0 1 8-2.5A4.5 4.5 0 0 1 20 10c0 6-8 11-8 11z",
    settings: "M4 7h10M18 7h2M4 17h2M10 17h10M16 4v6M8 14v6",
};
import { Overview } from "../overview/Overview";
import { NAV, targetForLink, type Screen } from "./screens";
import {
    badgeCount,
    openIncidents,
    isPaused,
    pauseUntil,
    trayAction,
    trayTooltip,
    trayTone,
    type OpenIncident,
    type TrayFacts,
} from "../tray/model";
import { dueNotifications, type NotifiableIncident } from "../tray/notify";
import { focusWindow, quitApp, setTrayState, subscribeTrayMenus } from "../tray/shell";
import { ipcEvents, type EventStream } from "./stream";
import {
    applyTheme,
    browserMedia,
    loadThemeChoice,
    resolveTheme,
    watchSystemTheme,
    type MediaQuery,
} from "../theme/apply";
import { setLocale, t, useLocale } from "../i18n/en";
import { DAEMON_STOPPED_EVENT, SETTING_SAVED_EVENT } from "../settings/backend";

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
    /** Defaults to `events.subscribe`; tests pass their own. */
    stream?: EventStream;
    /** Defaults to `settings.get` → `app.theme`; tests pass their own. */
    loadTheme?: () => Promise<unknown>;
    /** Defaults to `settings.get` → `app.locale`, read once at boot; tests pass their own. */
    loadLocale?: () => Promise<unknown>;
    /** Defaults to the window's `matchMedia`; tests pass their own. */
    matchMedia?: MediaQuery;
    /** Defaults to `settings.set`; tests pass their own and read what the toggle wrote. */
    setSetting?: SettingsBackend["set"];
    /** Defaults to `settings.get` through the shell; tests pass their own so Settings can be typed
     * into. */
    settings?: SettingsBackend;
}

export function App({
    loadStatus = daemonStatus,
    startMonitoring = ipcStartMonitoring,
    subscribeDeepLink = subscribeDeepLinks,
    backend = ipcIncident,
    subscribeTray = subscribeTrayMenus,
    stream = ipcEvents,
    loadTheme = loadThemeChoice,
    loadLocale = loadLocaleChoice,
    matchMedia = browserMedia,
    setSetting = ipcSettings.set,
    settings = ipcSettings,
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
    // §11.5: the one toast a new open critical earns, and the ids that already had theirs — kept
    // across batches in a ref, because a toast is not state the next read may recompute.
    const [toast, setToast] = useState<{ id: string; title: string } | null>(null);
    const notified = useRef<string[]>([]);
    const baseline = useRef(false);
    const [now, setNow] = useState(() => Date.now());
    // §8: when a call fails after the daemon was Live, the last data stays on screen but the
    // window says it is stale, with the time of the last good answer.
    const [lastGood, setLastGood] = useState<string | null>(null);
    const [stale, setStale] = useState<{ at: string; reason: string } | null>(null);
    // Bumped by every batch. Each screen takes it as a prop and re-reads its data in place (T-176):
    // keying a screen on it remounted the screen every second, which reset its state, showed the
    // loading line again and dropped what the user was typing.
    const [revision, setRevision] = useState(0);
    /** The theme the toggle writes next: the last resolved one, so `system` flips to a literal. */
    const [themeChoice, setThemeChoice] = useState<ThemeName | null>(null);
    // T-290: Settings writes `app.theme` too; each saved change re-reads it so it applies at once.
    const [themeVersion, setThemeVersion] = useState(0);
    useEffect(() => {
        const onSaved = (event: Event) => {
            if ((event as CustomEvent<string>).detail === "app.theme") setThemeVersion(version => version + 1);
        };
        window.addEventListener(SETTING_SAVED_EVENT, onSaved);
        return () => window.removeEventListener(SETTING_SAVED_EVENT, onSaved);
    }, []);
    // §8: *Hentikan daemon* is an action, not a key. Once the daemon accepted it, the window asks
    // `status.get` again and shows the notice — a stopped monitor must not leave live data on
    // screen. The short wait covers the tick between the answer and the socket going away.
    useEffect(() => {
        const onStopped = () => {
            window.setTimeout(() => {
                void loadStatus().then(next => setState(next)).catch(() => {});
            }, 400);
        };
        window.addEventListener(DAEMON_STOPPED_EVENT, onStopped);
        return () => window.removeEventListener(DAEMON_STOPPED_EVENT, onStopped);
    }, [loadStatus]);

    // §3's `app.locale`: the window redraws from the new table the moment it changes, and the
    // language the daemon reports at boot is the one the first frame draws in (T-240).
    const activeLocale = useLocale();

    // The icon's clock: a pause must visibly count down without a daemon round trip.
    useEffect(() => {
        const tick = window.setInterval(() => setNow(Date.now()), 30_000);
        return () => window.clearInterval(tick);
    }, []);

    // The badge's input: every episode's own severity and the daemon's `open` flag. Re-read on
    // each batch, so an acknowledgement or a snooze made elsewhere clears the badge (T-178).
    useEffect(() => {
        backend
            .timelineQuery()
            .then(entries => {
                setIncidents(
                    openIncidents(
                        entries.flatMap(entry =>
                            entry.kind === "episode"
                                ? [{ severity: entry.episode.severity, open: entry.episode.open }]
                                : [],
                        ),
                    ),
                );
                // §11.5: a new open critical raises one toast, through `tray/notify.ts` so the
                // rule has one home. High never toasts on the default preset, so only criticals
                // enter the list. The first read is the baseline: an incident that was already
                // open when the window opened is not news, and its badge is on screen.
                const criticals: NotifiableIncident[] = entries.flatMap(entry =>
                    entry.kind === "episode" &&
                    entry.episode.severity === "critical" &&
                    entry.episode.open === true
                        ? [
                              {
                                  id: entry.episode.incident_id ?? entry.episode.id,
                                  severity: "critical" as const,
                                  // `open` already folds both: acknowledged and snoozed are closed.
                                  acknowledged: false,
                                  snoozedUntil: null,
                              },
                          ]
                        : [],
                );
                const due = dueNotifications(criticals, {
                    now: Date.now(),
                    alreadyNotified: notified.current,
                });
                notified.current = [...notified.current, ...criticals.map(one => one.id)];
                const first = baseline.current ? due[0] : undefined;
                baseline.current = true;
                if (!first) return;
                const episode = entries.find(
                    entry => entry.kind === "episode" && (entry.episode.incident_id ?? entry.episode.id) === first.id,
                );
                setToast({
                    id: first.id,
                    title:
                        (episode?.kind === "episode" ? episode.episode.title : undefined) ??
                        t("app.a_critical_incident_is_open"),
                });
            })
            // A timeline that cannot answer leaves the badge empty rather than inventing one.
            .catch(() => setIncidents([]));
    }, [backend, revision]);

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
            if (cancelled) return;
            setState(next);
            if (next.state === "live") setLastGood(new Date().toLocaleTimeString());
        });
        return () => {
            cancelled = true;
        };
    }, [loadStatus]);

    // §3: `app.theme` picks the root's `data-theme`, and `system` follows the desktop live. A
    // settings call that fails (no daemon yet) leaves the default in place rather than nothing.
    useEffect(() => {
        let cancelled = false;
        let stop: (() => void) | undefined;
        const prefersDark = () => matchMedia?.("(prefers-color-scheme: dark)")?.matches ?? false;
        loadTheme()
            .then((choice) => {
                if (cancelled) return;
                const resolved = resolveTheme(choice, prefersDark());
                applyTheme(resolved);
                setThemeChoice(resolved);
                if (choice === "system") {
                    stop = watchSystemTheme((dark) => {
                        const followed: ThemeName = dark ? "dark" : "light";
                        applyTheme(followed);
                        setThemeChoice(followed);
                    }, matchMedia);
                }
            })
            .catch(() => {
                if (!cancelled) applyTheme("dark");
            });
        return () => {
            cancelled = true;
            stop?.();
        };
    }, [themeVersion, loadTheme, matchMedia]);

    // `app.locale` is read once, here, rather than in one screen: it belongs to the window, not to
    // the settings page, and it must not be re-read on every batch (the settings screen's own
    // `settings.load` is the one read a batch may not repeat, §11.7). A failed read leaves English.
    useEffect(() => {
        let cancelled = false;
        loadLocale()
            .then(choice => {
                if (!cancelled) setLocale(choice === "id" ? "id" : "en");
            })
            .catch(() => {
                if (!cancelled) setLocale("en");
            });
        return () => {
            cancelled = true;
        };
    }, [loadLocale]);

    // §3's toggle: it writes `app.theme`, so the choice survives the window (the theme applies at
    // once rather than after the round trip). A failed write leaves the window on the new theme and
    // the next launch on the old one, which the Settings screen shows.
    const toggleTheme = () => {
        const next: ThemeName = themeChoice === "light" ? "dark" : "light";
        applyTheme(next);
        setThemeChoice(next);
        void setSetting("app.theme", next).catch(() => {});
    };

    const live = state !== null && state.state === "live";

    // docs/desktop.md §4–5, §7: a hidden window drops its `events.subscribe` (`tray/lifecycle.ts`).
    // The page's own visibility is the signal. The tray is on here: with it off, closing the
    // window quits, so no hidden phase is reached (`reduceLifecycle`'s `trayEnabled` argument).
    const [lifecycle, dispatchLifecycle] = useReducer(
        (current: Lifecycle, event: LifecycleEvent) => reduceLifecycle(current, event, true),
        undefined,
        initialLifecycle,
    );
    useEffect(() => {
        const onVisibility = () => {
            const now = Date.now();
            dispatchLifecycle(
                document.visibilityState === "hidden" ? { type: "hide", now } : { type: "show", now },
            );
        };
        document.addEventListener("visibilitychange", onVisibility);
        return () => document.removeEventListener("visibilitychange", onVisibility);
    }, []);
    useEffect(() => {
        if (lifecycle.phase !== "hidden") return;
        const timer = window.setTimeout(
            () => dispatchLifecycle({ type: "tick", now: Date.now() }),
            FREEZE_AFTER_MS,
        );
        return () => window.clearTimeout(timer);
    }, [lifecycle.phase]);
    const subscribing = live && subscriptionActive(lifecycle.phase);

    // §5 "push, not poll": one `events.subscribe` in flight while the window is visible, each
    // batch refreshing status and (by revision) the open screen. A hidden window is destroyed, so
    // it has no subscription to keep (§7).
    useEffect(() => {
        if (!subscribing) return;
        let stopped = false;
        let timer: number | undefined;

        const pump = async (): Promise<void> => {
            try {
                const batch = await stream.subscribe();
                if (stopped) return;
                setStale(null);
                setLastGood(new Date().toLocaleTimeString());
                if (batch.events.length > 0 || batch.dropped > 0) setRevision(current => current + 1);
                const next = await loadStatus();
                if (stopped) return;
                setState(next);
                if (next.state !== "live") {
                    setStale({ at: new Date().toLocaleTimeString(), reason: next.reason });
                    return;
                }
                setLastGood(new Date().toLocaleTimeString());
            } catch (problem) {
                if (stopped) return;
                // §8: no retry loop against a daemon that just refused; the banner offers the way
                // back and the data on screen is marked stale, never passed off as live.
                setStale({ at: new Date().toLocaleTimeString(), reason: String(problem) });
                return;
            }
            timer = window.setTimeout(() => void pump(), 250);
        };

        void pump();
        return () => {
            stopped = true;
            if (timer !== undefined) window.clearTimeout(timer);
        };
    }, [subscribing, stream, loadStatus]);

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

    const liveStatus = state !== null && state.state === "live" ? state : null;
    const facts: TrayFacts = {
        degradedSensors: liveStatus ? liveStatus.gaps.length : 0,
        failingSinks: 0,
        openCritical: incidents.filter(
            incident => incident.open && incident.severity === "critical",
        ).length,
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
            <div className="ah-window" style={{ padding: "3rem 2rem" }} role="status">
                <ResizeEdges />
                <div className="ah-plain-bar" data-tauri-drag-region>
                    <WindowControls />
                </div>
                {t("app.asking_the_daemon")}</div>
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

    const paused = isPaused(pausedUntil, now);
    const snoozed = isPaused(snoozedUntil, now);
    const statusText = paused
        ? t("app.paused_minutes_min_left", {
              minutes: Math.round(((pausedUntil ?? 0) - now) / 60_000),
          })
        : snoozed
          ? t("app.snoozed_minutes_min_left", {
              minutes: Math.round(((snoozedUntil ?? 0) - now) / 60_000),
          })
          : t("app.watching");

    return (
        <div className="ah-window ah-window-shell" data-locale={activeLocale}>
            <ResizeEdges />
            <aside className="ah-sidebar">
                <div className="ah-brand" data-tauri-drag-region>
                    <svg
                        width="24"
                        height="24"
                        viewBox="0 0 24 24"
                        fill="none"
                        stroke="currentColor"
                        strokeWidth="2"
                        strokeLinecap="round"
                        strokeLinejoin="round"
                        aria-hidden="true"
                    >
                        <path d="M12 3l7 3v6c0 4.5-3 7.5-7 9-4-1.5-7-4.5-7-9V6z" />
                    </svg>
                    <span className="ah-brand-name">{t("app.agenthound")}</span>
                </div>
                <nav aria-label={t("app.screens")} className="ah-side-nav">
                    {NAV.map(item => (
                        <button
                            key={item.screen}
                            type="button"
                            className="ah-side-item"
                            data-pinned={item.screen === "settings" ? "true" : undefined}
                            onClick={() => goTo(item.screen)}
                            aria-current={screen === item.screen ? "page" : undefined}
                            title={item.label}
                        >
                            <svg viewBox="0 0 24 24" aria-hidden="true" className="ah-side-icon">
                                <path d={NAV_ICONS[item.screen] ?? NAV_ICONS.overview} />
                            </svg>
                            {item.label}
                        </button>
                    ))}
                </nav>
            </aside>
            <div className="ah-right">
            <header className="ah-header" data-tauri-drag-region>
                <div className="ah-header-row" data-tauri-drag-region>
                    <h1 className="ah-header-title" data-tauri-drag-region>
                        {NAV.find(item => item.screen === screen)?.label ?? ""}
                    </h1>
                    <div className="ah-status" aria-label={t("app.tray")} data-tauri-drag-region>
                        <span role="img" aria-label={t("app.tray_tone", { tone })} data-tone={tone}>
                            ●
                        </span>
                        <span>{statusText}</span>
                        {badge > 0 && <Pill tone="critical">{t("app.count_open", { count: badge })}</Pill>}
                        <Button variant="quiet" onClick={() => void refresh()}>
                            {t("app.refresh")}</Button>
                        <Button
                            variant="secondary"
                            onClick={toggleTheme}
                            aria-label={t("app.theme_toggle", {
                                theme: themeChoice ?? "dark",
                                next: themeChoice === "light" ? "dark" : "light",
                            })}
                        >
                            {themeChoice === "light" ? "☀" : "☾"}
                        </Button>
                    </div>
                    <WindowControls />
                </div>
            </header>
            {toast && (
                <div className="ah-toast" data-testid="toast" role="status" aria-label={t("app.toast")}>
                    <button
                        type="button"
                        className="ah-toast-open"
                        onClick={() => {
                            // A toast click opens the incident in the app, never a browser
                            // (§11.5): the same place a deep link puts it.
                            setScreen("timeline");
                            setIncidentId(toast.id);
                            setToast(null);
                        }}
                    >
                        <strong>{t("app.critical")}</strong> {toast.title}
                    </button>
                    <Button
                        variant="quiet"
                        aria-label={t("app.dismiss_notification")}
                        onClick={() => setToast(null)}
                    >
                        {t("app.dismiss")}</Button>
                </div>
            )}
            <div className="ah-scroll" data-testid="scroll-area">
            <main className="ah-main">
                {stale && (
                    <p role="alert" aria-label={t("app.daemon_stale")} className="ah-banner">
                        <strong>{t("app.the_daemon_stopped_answering_at")}{stale.at}.</strong> {t("app.showing_the_last_data_from")}{lastGood ?? t("app.before_it_went_quiet")}{t("app.which_may_be_out_of_date")}{" "}
                        <code>{stale.reason}</code>
                    </p>
                )}
                {quitNotice && (
                    <p role="status" className="ah-banner">
                        {quitNotice}
                    </p>
                )}
                <div className="ah-main-body">
                    {screen === "overview" && (
                        <Overview
                            revision={revision}
                            status={state}
                            incidents={backend}
                            onNavigate={setScreen}
                            onOpenIncident={id => {
                                setScreen("timeline");
                                setIncidentId(id);
                            }}
                        />
                    )}
                    {screen === "agents" && <Agents revision={revision} />}
                    {screen === "timeline" &&
                        (incidentId ? (
                            <Incident
                                revision={revision}
                                id={incidentId}
                                backend={backend}
                                onBack={() => setIncidentId(null)}
                            />
                        ) : (
                            <Timeline
                                revision={revision}
                                backend={backend}
                                onOpenIncident={setIncidentId}
                            />
                        ))}
                    {screen === "settings" && (
                        <Settings
                            revision={revision}
                            backend={settings}
                            rulesBundle={liveStatus?.rules_bundle}
                        />
                    )}
                    {screen === "doctor" && <Doctor revision={revision} />}
                    {screen === "setup" && <Wizard onComplete={() => goTo("overview")} />}
                </div>
            </main>
            </div>
            </div>
        </div>
    );
}
