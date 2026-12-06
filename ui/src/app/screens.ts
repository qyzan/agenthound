// The window's screens and the one place that decides which one is showing
// (`docs/desktop.md` §2, §4). Kept free of React so the deep-link mapping is testable on its own.

import { t } from "../i18n/en";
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
    // A getter, not a value: the tab's label is read at draw time, so `app.locale` switches the
    // navigation with the rest of the window instead of freezing the language it was imported in.
    {
        screen: "overview",
        get label() {
            return t("screens.home");
        },
    },
    {
        screen: "timeline",
        get label() {
            return t("screens.activity");
        },
    },
    {
        screen: "agents",
        get label() {
            return t("screens.agents");
        },
    },
    {
        screen: "doctor",
        get label() {
            return t("screens.health");
        },
    },
    {
        screen: "settings",
        get label() {
            return t("screens.settings");
        },
    },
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
