// `docs/desktop.md` §8: when the daemon is not there the window says so, in full, with the reason
// and one button that starts it — never an empty timeline, never a placeholder verdict.

import React, { useState } from "react";

export interface DaemonNoticeProps {
    reason: string;
    onStart: () => Promise<void>;
    onRecheck: () => Promise<void>;
}

export function DaemonNotice({ reason, onStart, onRecheck }: DaemonNoticeProps) {
    const [busy, setBusy] = useState<"start" | "check" | null>(null);
    const [error, setError] = useState<string | null>(null);

    const run = async (which: "start" | "check", action: () => Promise<void>) => {
        setBusy(which);
        setError(null);
        try {
            await action();
        } catch (problem) {
            setError(String(problem));
        } finally {
            setBusy(null);
        }
    };

    return (
        <div style={page} role="alert" aria-label="daemon not running">
            <h1 style={title}>agenthound is not monitoring yet</h1>
            <p style={lead}>
                The daemon that watches this machine is not answering, so there is nothing to show.
                Nothing below is a guess: coverage is unknown until it starts.
            </p>
            <p style={reasonLine}>
                <code>{reason}</code>
            </p>
            <div style={{ display: "flex", gap: "0.5rem" }}>
                <button
                    onClick={() => run("start", onStart)}
                    disabled={busy !== null}
                    style={{ padding: "0.5rem 1rem" }}
                >
                    Start monitoring
                </button>
                <button
                    onClick={() => run("check", onRecheck)}
                    disabled={busy !== null}
                    style={{ padding: "0.5rem 1rem" }}
                >
                    Check again
                </button>
            </div>
            {error && (
                <p role="alert" style={{ color: "#dc3545" }}>
                    Could not start the daemon: {error}
                </p>
            )}
            <p style={footnote}>
                *Start monitoring* runs <code>agenthoundd</code> next to this app (or on your
                <code> PATH</code>) and waits for its socket. Quitting the window never stops it.
            </p>
        </div>
    );
}

const page: React.CSSProperties = {
    padding: "3rem 2rem",
    fontFamily: "system-ui",
    maxWidth: "640px",
    margin: "0 auto",
};
const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1rem" };
const lead: React.CSSProperties = { fontSize: "0.95rem", color: "#333", lineHeight: 1.5 };
const reasonLine: React.CSSProperties = {
    fontSize: "0.85rem",
    background: "#f8f9fa",
    border: "1px solid #e9ecef",
    borderRadius: "0.25rem",
    padding: "0.5rem",
    overflowX: "auto",
};
const footnote: React.CSSProperties = { marginTop: "1.5rem", fontSize: "0.8rem", color: "#666" };
