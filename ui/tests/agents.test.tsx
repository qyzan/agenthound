// T-234: the Agents screen shows each running session as `proxied` or `direct` (ADR-0012 §5) —
// read from `sessions.list`, never inferred from a pid or from an environment variable.

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import React from "react";
import { afterEach, describe, expect, it } from "vitest";

import { Agents, isBackgroundService } from "../src/agents/Agents";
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
    children: 0,
};

const DIRECT: SessionRow = {
    id: "sensor-4343",
    pid: 4343,
    family: "codex",
    argv0: null,
    started_at: 1_796_521_600,
    mode: "direct",
    source: "sensor",
    // T-282: the agent's Electron helpers folded into the root.
    children: 5,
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

describe("agents sessions: command and background service (T-287)", () => {
    it("agents_session_says_a_codex_app_server_is_a_background_service", async () => {
        const server: SessionRow = { ...DIRECT, cmdline: ["node", "codex", "app-server"] };
        const { container } = render(<Agents backend={backend([server])} />);
        await waitFor(() => expect(container.querySelector("[data-session-pid]")).not.toBeNull());
        const card = container.querySelector("[data-session-pid]");
        expect(card?.querySelector('[data-testid="session-command"]')?.textContent).toBe("node codex app-server");
        expect(card?.textContent).toContain("Background service");
    });

    it("agents_session_with_an_ordinary_command_is_not_called_a_service", async () => {
        const plain: SessionRow = { ...DIRECT, cmdline: ["claude", "--resume"] };
        const { container } = render(<Agents backend={backend([plain, { ...PROXIED, id: "w2", pid: 1 }])} />);
        await waitFor(() => expect(container.querySelectorAll("[data-session-pid]").length).toBe(2));
        expect(container.textContent).toContain("claude --resume");
        expect(container.textContent).not.toContain("Background service");
        expect(isBackgroundService(["electron", "--type=utility"])).toBe(true);
        expect(isBackgroundService(["server"])).toBe(false);
    });
});

describe("agents", () => {
    it("agents_shows_proxied_and_direct_sessions", async () => {
        const { container } = render(<Agents backend={backend([PROXIED, DIRECT])} />);
        await waitFor(() =>
            expect(container.querySelector('[data-session-mode="proxied"]')).not.toBeNull(),
        );
        const proxied = container.querySelector('[data-session-mode="proxied"]');
        const direct = container.querySelector('[data-session-mode="direct"]');
        // T-283: "proxied" is said as what it means; a session agenthound only noticed carries no
        // "direct" chip. The card shows the family, pid, how long it ran and the child count.
        expect(proxied?.textContent).toContain("Started by agenthound");
        expect(proxied?.textContent).toContain("/usr/local/bin/claude");
        expect(direct?.textContent).not.toContain("direct");
        expect(direct?.textContent).not.toContain("Started by agenthound");
        expect(direct?.textContent).toContain("codex");
        expect(direct?.textContent).toContain("4343");
        expect(direct?.textContent).toContain("Child processes5");
        expect(direct?.textContent).toMatch(/Running for\d+ (min|h)|Running forunder a minute/);
    });

    it("agents_session_cards_show_children_and_a_run_time", async () => {
        const started = Math.floor(Date.now() / 1000) - 2 * 3600 - 5 * 60;
        const { container } = render(
            <Agents backend={backend([{ ...DIRECT, started_at: started, children: 3 }])} />,
        );
        await waitFor(() => expect(container.querySelector("[data-session-pid]")).not.toBeNull());
        const card = container.querySelector("[data-session-pid]");
        expect(card?.textContent).toContain("2 h 5 min");
        expect(card?.textContent).toContain("Child processes3");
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
        expect(screen.queryByText("Started by agenthound")).toBeNull();
    });
});
