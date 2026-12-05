// The window's screens and the one place that decides which one is showing
// (`docs/desktop.md` §2, §4). Kept free of React so the deep-link mapping is testable on its own.

import type { DeepLink } from "../tray/deepLink";

export type Screen = "overview" | "agents" | "timeline" | "settings" | "doctor" | "setup";

export interface NavItem {
    screen: Screen;
    label: string;
}

/**
 * Every screen the window can show, in the order the tabs list them (§2.1–§2.6, Calm): the label is
 * the one the design prints, and the screen id stays the implementation's name for it.
 */
export const NAV: NavItem[] = [
    { screen: "overview", label: "Home" },
    { screen: "timeline", label: "Activity" },
    { screen: "agents", label: "Agents" },
    { screen: "doctor", label: "Health" },
    { screen: "settings", label: "Settings" },
];

/** Where a deep link lands: a screen, and the incident to open when the link names one. */
export interface LinkTarget {
    screen: Screen;
    incident?: string;
}

/**
 * `agenthound://` links pick a screen (§4). An incident link opens that incident on the timeline
 * screen — `incident.get` answers it (§5), so the id travels instead of being dropped.
 */
export function targetForLink(link: DeepLink): LinkTarget {
    switch (link.kind) {
        case "settings":
            return { screen: "settings" };
        case "timeline":
            return { screen: "timeline" };
        case "incident":
            return { screen: "timeline", incident: link.id };
    }
}
