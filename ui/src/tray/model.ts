// The tray as a model: what its icon and badge say, what its menu offers, and what a pause means
// (`docs/desktop.md` §4). Kept free of Tauri so the window and the tests see the same rules.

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

export interface OpenIncident {
    severity: "low" | "medium" | "high" | "critical";
    acknowledged: boolean;
}

/** Open critical/high incidents; acknowledging clears the badge. */
export function badgeCount(incidents: OpenIncident[]): number {
    return incidents.filter(
        incident =>
            !incident.acknowledged && (incident.severity === "critical" || incident.severity === "high"),
    ).length;
}

export type TrayMenuItem = "open" | "snooze" | "pause" | "cut" | "quit";

export const TRAY_MENU: { id: TrayMenuItem; label: string }[] = [
    { id: "open", label: "Open" },
    { id: "snooze", label: "Snooze 1 h" },
    { id: "pause", label: "Pause monitoring" },
    { id: "cut", label: "Cut the cord" },
    { id: "quit", label: "Quit" },
];

/** Quit stops the app, never the daemon: the confirmation says so (§4). */
export function quitConfirmation(): string {
    return "Quit stops the app only. The daemon keeps running and keeps watching this machine.";
}
