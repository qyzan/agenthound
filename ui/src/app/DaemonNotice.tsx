// `docs/desktop.md` §8: when the daemon is not there the window says so, in full, with the reason
// and one button that starts it — never an empty timeline, never a placeholder verdict.

import React, { useState } from "react";

import { Button, Card } from "../components/primitives";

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
        <div
            className="ah-window"
            style={{ padding: "3rem 2rem" }}
            role="alert"
            aria-label="daemon not running"
        >
            <Card className="ah-notice">
                <h1 style={title}>agenthound is not monitoring yet</h1>
                <p style={lead}>
                    The daemon that watches this machine is not answering, so there is nothing to
                    show. Nothing below is a guess: coverage is unknown until it starts.
                </p>
                <p style={reasonLine}>
                    <code>{reason}</code>
                </p>
                <div style={{ display: "flex", gap: "0.5rem" }}>
                    <Button
                        variant="primary"
                        onClick={() => run("start", onStart)}
                        disabled={busy !== null}
                    >
                        Start monitoring
                    </Button>
                    <Button
                        variant="secondary"
                        onClick={() => run("check", onRecheck)}
                        disabled={busy !== null}
                    >
                        Check again
                    </Button>
                </div>
                {error && (
                    <p role="alert" className="ah-banner">
                        Could not start the daemon: {error}
                    </p>
                )}
                <p style={footnote}>
                    *Start monitoring* runs <code>agenthoundd</code> next to this app (or on your
                    <code> PATH</code>) and waits for its socket. Quitting the window never stops it.
                </p>
            </Card>
        </div>
    );
}

const title: React.CSSProperties = { fontSize: "1.5rem", marginBottom: "1rem" };
const lead: React.CSSProperties = { fontSize: "0.95rem", lineHeight: 1.5 };
const reasonLine: React.CSSProperties = {
    fontSize: "0.85rem",
    fontFamily: "var(--ah-font-mono)",
    borderRadius: "var(--ah-radius-md)",
    padding: "0.5rem",
    overflowX: "auto",
};
const footnote: React.CSSProperties = { marginTop: "1.5rem", fontSize: "0.8rem" };
