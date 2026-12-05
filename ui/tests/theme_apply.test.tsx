import { render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { describe, expect, it } from "vitest";

import { App } from "../src/app/App";
import type { DaemonState } from "../src/ipc_client";

const LIVE: DaemonState = {
    state: "live",
    verdict: "Watching, nothing suspicious",
    posture: "ok 0",
    sensors: ["net"],
    gaps: [],
};

const noLinks = () => () => {};
const quietStream = { subscribe: async () => ({ events: [], dropped: 0 }) };

/** A `matchMedia` stub whose result a test can flip, like the desktop switching at dusk. */
function fakeMedia(initialDark: boolean) {
    const listeners = new Set<(event: MediaQueryListEvent) => void>();
    const list = {
        matches: initialDark,
        media: "(prefers-color-scheme: dark)",
        addEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
            listeners.add(listener);
        },
        removeEventListener: (_type: string, listener: (event: MediaQueryListEvent) => void) => {
            listeners.delete(listener);
        },
    };
    const flip = (dark: boolean) => {
        list.matches = dark;
        for (const listener of listeners) listener({ matches: dark } as MediaQueryListEvent);
    };
    return { media: (() => list as unknown as MediaQueryList) as (q: string) => MediaQueryList, flip, listeners };
}

describe("theme", () => {
    const themeOf = () => document.documentElement.dataset.theme;

    it("theme_dark_sets_the_root", async () => {
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => "dark"}
            />,
        );
        await waitFor(() => expect(themeOf()).toBe("dark"));
        await screen.findByText(/Watching, nothing suspicious/);
    });

    it("theme_light_sets_the_root", async () => {
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => "light"}
            />,
        );
        await waitFor(() => expect(themeOf()).toBe("light"));
    });

    it("theme_system_follows_the_media_query_and_switches_live", async () => {
        const { media, flip } = fakeMedia(false);
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => "system"}
                matchMedia={media}
            />,
        );
        await waitFor(() => expect(themeOf()).toBe("light"));

        flip(true);
        await waitFor(() => expect(themeOf()).toBe("dark"));

        flip(false);
        await waitFor(() => expect(themeOf()).toBe("light"));
    });

    it("theme_unknown_value_falls_back_to_dark", async () => {
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => "sepia"}
            />,
        );
        await waitFor(() => expect(themeOf()).toBe("dark"));
    });

    it("theme_fresh_config_renders_dark", async () => {
        // §3: a config that has never set `app.theme` gets dark, and no daemon answer still does.
        render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => undefined}
            />,
        );
        await waitFor(() => expect(themeOf()).toBe("dark"));

        const failing = render(
            <App
                loadStatus={async () => LIVE}
                subscribeDeepLink={noLinks}
                stream={quietStream}
                loadTheme={async () => {
                    throw new Error("no daemon");
                }}
            />,
        );
        failing.unmount();
        expect(themeOf()).toBe("dark");
    });
});
