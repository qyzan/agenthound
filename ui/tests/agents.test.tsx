// T-234: the Agents screen shows each running session as `proxied` or `direct` (ADR-0012 §5) —
// read from `sessions.list`, never inferred from a pid or from an environment variable.

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { afterEach, describe, expect, it } from "vitest";

import { Agents } from "../src/agents/Agents";
import type { AgentRow, AgentsBackend, SessionRow } from "../src/agents/backend";

afterEach(cleanup);

const ROW: AgentRow = {
    family: "claude-code",
    path: "/home/fixture/.claude",
    version: "2.0.1",
    shadow: false,
    channel: "npm",
};

const PROXIED: SessionRow = {
    id: "wrapped-1-2",
    pid: 4242,
    family: "claude-code",
    argv0: "/usr/local/bin/claude",
    started_at: 1_796_521_600,
    mode: "proxied",
    source: "wrapper",
};

const DIRECT: SessionRow = {
    id: "sensor-4343",
    pid: 4343,
    family: "codex",
    argv0: null,
    started_at: 1_796_521_600,
    mode: "direct",
    source: "sensor",
};

function backend(sessions: SessionRow[] | null): AgentsBackend {
    return {
        list: async () => [ROW],
        sessions:
            sessions === null
                ? undefined
                : async () => sessions,
    };
}

describe("agents", () => {
    it("agents_shows_proxied_and_direct_sessions", async () => {
        const { container } = render(<Agents backend={backend([PROXIED, DIRECT])} />);
        await waitFor(() =>
            expect(container.querySelector('[data-session-mode="proxied"]')).not.toBeNull(),
        );
        const proxied = container.querySelector('[data-session-mode="proxied"]');
        const direct = container.querySelector('[data-session-mode="direct"]');
        expect(proxied?.textContent).toContain("proxied");
        expect(proxied?.textContent).toContain("/usr/local/bin/claude");
        expect(direct?.textContent).toContain("direct");
        expect(direct?.textContent).toContain("pid 4343");
    });

    it("agents_says_so_when_the_daemon_reports_no_sessions", async () => {
        // Negative: a daemon that answers an empty list is different from one that cannot answer,
        // and neither may read as "proxied".
        const empty = render(<Agents backend={backend([])} />);
        await waitFor(() =>
            expect(empty.container.textContent).toContain("No agent session is running."),
        );
        expect(empty.container.querySelector("[data-session-mode]")).toBeNull();

        cleanup();
        const silent = render(<Agents backend={backend(null)} />);
        await waitFor(() =>
            expect(silent.container.textContent).toContain("Session state not reported"),
        );
        expect(screen.queryByText("proxied")).toBeNull();
    });
});
