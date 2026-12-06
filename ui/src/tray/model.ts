// The tray as a model: what its icon and badge say, what its menu offers, and what a pause means
// (`docs/desktop.md` §4). Kept free of Tauri so the window and the tests see the same rules.

import { subscribeLocale, t } from "../i18n/en";

export type TrayTone = "calm" | "amber" | "red";

export type PauseMinutes = 15 | 60 | 240;

export const PAUSE_CHOICES: PauseMinutes[] = [15, 60, 240];

export interface TrayFacts {
    degradedSensors: number;
    failingSinks: number;
    openCritical: number;
    /** Epoch ms; `null` when nothing is paused. */
    pausedUntil: number | null;
    now: number;
}

/** A pause is always time-boxed and resumes itself; nothing here can silence permanently. */
export function isPaused(pausedUntil: number | null, now: number): boolean {
    return pausedUntil !== null && pausedUntil > now;
}

export function pauseUntil(now: number, minutes: PauseMinutes): number {
    return now + minutes * 60_000;
}

/** Red on an open critical, amber when a sensor is degraded, a sink is failing or monitoring is
 * paused, calm otherwise — severity is never colour alone (the `aria-label` carries it too). */
export function trayTone(facts: TrayFacts): TrayTone {
    if (facts.openCritical > 0) return "red";
    if (facts.degradedSensors > 0 || facts.failingSinks > 0 || isPaused(facts.pausedUntil, facts.now)) {
        return "amber";
    }
    return "calm";
}

/** §4's severity words, as the daemon sends them. */
export type SeverityWord = "low" | "medium" | "high" | "critical";

/** The word a daemon answer carries, or `null` when it sent none. */
export function severityWord(value: unknown): SeverityWord | null {
    return value === "low" || value === "medium" || value === "high" || value === "critical"
        ? value
        : null;
}

export interface OpenIncident {
    /** The incident's own severity, or `null` when the daemon reported none. */
    severity: SeverityWord | null;
    /** The daemon's `open` flag: not acknowledged, not inside a snooze window (§4). */
    open: boolean;
}

/** Open critical/high incidents. The daemon decides `open`; this only counts what it sent. */
export function badgeCount(incidents: OpenIncident[]): number {
    return incidents.filter(
        incident =>
            incident.open && (incident.severity === "critical" || incident.severity === "high"),
    ).length;
}

export type TrayMenuItem = "open" | "snooze" | "pause" | "cut" | "quit";

function trayMenuTable(): { id: TrayMenuItem; label: string }[] {
    return [
        { id: "open", label: t("tray.open") },
        { id: "snooze", label: t("tray.snooze_1_h") },
        { id: "pause", label: t("tray.pause_monitoring") },
        { id: "cut", label: t("tray.cut_the_cord") },
        { id: "quit", label: t("tray.quit") },
    ];
}

export let TRAY_MENU: { id: TrayMenuItem; label: string }[] = trayMenuTable();

/** `app.locale` changed: the menu's labels are read again in the new language. */
subscribeLocale(() => {
    TRAY_MENU = trayMenuTable();
});

/** Quit stops the app, never the daemon: the confirmation says so (§4). */
export function quitConfirmation(): string {
    return t("tray.quit_stops_the_app_only_the_daemon_keeps_running_and_keeps_watching_th");
}

/* ------------------------------------------------------------------ menu dispatch */

export type TrayAction =
    | { kind: "open" }
    | { kind: "snooze"; minutes: 60 }
    | { kind: "pause"; minutes: PauseMinutes }
    | { kind: "cut"; key: "alerts.no_egress"; value: true }
    | { kind: "quit"; confirmation: string };

/**
 * What one menu id means. The shell forwards the id unchanged (`ui/src/main.rs`), so this is the
 * only place the menu and its behaviour can disagree — and an id that is not in `TRAY_MENU` means
 * nothing at all rather than a guess.
 *
 * *Cut the cord* is §3's `alerts.no_egress` setting (`--no-egress`), not a block of its own
 * (ADR-0004: prevention stays opt-in).
 */
export function trayAction(menuId: string): TrayAction | null {
    switch (menuId) {
        case "open":
            return { kind: "open" };
        case "snooze":
            return { kind: "snooze", minutes: 60 };
        case "pause":
            return { kind: "pause", minutes: 60 };
        case "cut":
            return { kind: "cut", key: "alerts.no_egress", value: true };
        case "quit":
            return { kind: "quit", confirmation: quitConfirmation() };
        default:
            return null;
    }
}

/** What the native icon says when hovered: the tone word, and the badge when there is one. */
export function trayTooltip(tone: TrayTone, badge: number): string {
    return badge > 0
        ? t("tray.tooltip_open", { tone, count: badge })
        : t("tray.tooltip", { tone });
}

/**
 * The badge's and the hero's input: each episode's own severity and `open` flag.
 *
 * A tier is a detection band, not a severity — AI-REL-001 is D2 with severity critical — so
 * nothing here is derived from it (T-178); an episode without a severity has none.
 */
export function openIncidents(
    episodes: { severity?: string | null; open?: boolean }[],
): OpenIncident[] {
    return episodes.map(episode => ({
        severity: severityWord(episode.severity),
        open: episode.open === true,
    }));
}
