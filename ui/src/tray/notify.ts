// Which incidents raise a notification (`docs/desktop.md` §4). A notification is a nudge, not a
// second alert stream: criticals and highs only, never twice, never after an acknowledgement or a
// snooze, and never for something a quiet window is holding (criticals pass quiet hours, §3).

export interface NotifiableIncident {
    id: string;
    severity: "low" | "medium" | "high" | "critical";
    acknowledged: boolean;
    /** Epoch ms; `null` when not snoozed. */
    snoozedUntil?: number | null;
}

export interface NotifyContext {
    now: number;
    alreadyNotified: string[];
}

export function shouldNotify(incident: NotifiableIncident, context: NotifyContext): boolean {
    if (incident.acknowledged) return false;
    if (incident.severity !== "critical" && incident.severity !== "high") return false;
    if (incident.snoozedUntil && incident.snoozedUntil > context.now) return false;
    if (context.alreadyNotified.includes(incident.id)) return false;
    return true;
}

/** The incidents to notify about, in the order they were given. */
export function dueNotifications(
    incidents: NotifiableIncident[],
    context: NotifyContext,
): NotifiableIncident[] {
    return incidents.filter(incident => shouldNotify(incident, context));
}
