// The window's screens and the one place that decides which one is showing
// (`docs/desktop.md` §2, §4). Kept free of React so the deep-link mapping is testable on its own.

import type { DeepLink } from "../tray/deepLink";

export type Screen = "overview" | "agents" | "timeline" | "settings" | "doctor" | "setup";

export interface NavItem {
    screen: Screen;
    label: string;
}

/** Every screen the window can show, in the order the sidebar lists them. */
export const NAV: NavItem[] = [
    { screen: "overview", label: "Overview" },
    { screen: "agents", label: "Agents" },
    { screen: "timeline", label: "Timeline" },
    { screen: "doctor", label: "Doctor" },
    { screen: "settings", label: "Settings" },
];

/**
 * `agenthound://` links pick a screen (§4). An incident link opens the timeline, where that
 * incident's episode lives and can be expanded; the daemon has no `incident.get` yet, so the app
 * must not pretend it can show an incident on its own.
 */
export function screenForLink(link: DeepLink): Screen {
    switch (link.kind) {
        case "settings":
            return "settings";
        case "timeline":
        case "incident":
            return "timeline";
    }
}
