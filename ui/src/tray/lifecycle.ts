// Hide vs free memory (`docs/desktop.md` §7): hiding the window destroys its webview at once and the
// tray stays; the next open recreates it. A hidden window that kept its webview measured 122.9 MB
// against the 90 MB tray budget (T-056), so there is no grace period. With the tray off, closing the
// window is the whole app closing — launch on demand, 0 MB when closed (ADR-0006 decision 6).

/** Milliseconds hidden before the webview is destroyed: none, the tick right after hiding. */
export const FREEZE_AFTER_MS = 0;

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

/** Process memory in the four states, as `scripts/measure-pss.sh` measured this stack (PSS, MB,
 * `WEBKIT_DISABLE_DMABUF_RENDERER=1`). `hidden` is the transient state before the tick freezes it. */
export const MEASURED_MB: Record<Phase, number> = {
    open: 125.1,
    hidden: 122.9,
    destroyed: 80.5,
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
