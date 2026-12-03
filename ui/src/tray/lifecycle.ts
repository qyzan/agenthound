// Hide vs free memory (`docs/desktop.md` §7): a hidden window keeps its webview for a while, then
// the app destroys it and recreates it on the next open. With the tray off, closing the window is
// the whole app closing — launch on demand, 0 MB when closed (ADR-0006 decision 6).

/** N minutes hidden before the webview is destroyed. */
export const FREEZE_AFTER_MS = 15 * 60_000;

export type Phase = "open" | "hidden" | "destroyed" | "closed";

export interface Lifecycle {
    phase: Phase;
    /** Epoch ms when the window was hidden; `null` when it is visible. */
    hiddenSince: number | null;
}

export type LifecycleEvent =
    | { type: "show"; now: number }
    | { type: "hide"; now: number }
    | { type: "quit" }
    | { type: "tick"; now: number };

export function initialLifecycle(): Lifecycle {
    return { phase: "open", hiddenSince: null };
}

export function reduceLifecycle(
    state: Lifecycle,
    event: LifecycleEvent,
    trayEnabled: boolean,
): Lifecycle {
    switch (event.type) {
        case "show":
            return { phase: "open", hiddenSince: null };
        case "hide":
            // Without a tray icon there is nothing to come back to, so closing the window is quitting.
            return trayEnabled
                ? { phase: "hidden", hiddenSince: event.now }
                : { phase: "closed", hiddenSince: null };
        case "tick":
            if (state.phase !== "hidden" || state.hiddenSince === null) return state;
            return event.now - state.hiddenSince >= FREEZE_AFTER_MS
                ? { phase: "destroyed", hiddenSince: state.hiddenSince }
                : state;
        case "quit":
            return { phase: "closed", hiddenSince: null };
    }
}

/** Process memory in the four states, as T-092 measured this stack (PSS, MB). */
export const MEASURED_MB: Record<Phase, number> = {
    open: 151.8,
    hidden: 149.9,
    destroyed: 92.1,
    closed: 0,
};

/** `docs/desktop.md` §7 budgets: window open ≤ 150, tray alive ≤ 90, closed with no tray 0. */
export const BUDGET_MB: Record<Phase, number> = {
    open: 150,
    hidden: 90,
    destroyed: 90,
    closed: 0,
};

/** Whether the phase sits inside its budget — the number the app shows instead of hiding it. */
export function withinBudget(phase: Phase): boolean {
    return MEASURED_MB[phase] <= BUDGET_MB[phase];
}

/** `events.subscribe` belongs to a visible window: a hidden one drops it (`docs/desktop.md` §4–5),
 * which is why a tray with no window costs no wakeups. */
export function subscriptionActive(phase: Phase): boolean {
    return phase === "open";
}
