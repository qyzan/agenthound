// `docs/desktop.md` §8: when the daemon is not there the window says so, in full, with the reason
// and one button that starts it — never an empty timeline, never a placeholder verdict.

import React, { useState } from "react";

import { Button, Card } from "../components/primitives";
import { t } from "../i18n/en";
import { ResizeEdges, WindowControls } from "./WindowControls";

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
            aria-label={t("daemonnotice.daemon_not_running")}
        >
            {/* The shell's header is not on this screen, so the window controls are: a notice is
                not a reason to trap the user in a window with no close button (T-285). */}
            <ResizeEdges />
            <div className="ah-plain-bar" data-tauri-drag-region>
                <WindowControls />
            </div>
            <Card className="ah-notice">
                <h1 style={title}>{t("daemonnotice.agenthound_is_not_monitoring_yet")}</h1>
                <p style={lead}>
                    {t("daemonnotice.the_daemon_that_watches_this_machine_is_not_answering_so_there_is_nothin")}</p>
                <p style={reasonLine}>
                    <code>{reason}</code>
                </p>
                <div style={{ display: "flex", gap: "0.5rem" }}>
                    <Button
                        variant="primary"
                        onClick={() => run("start", onStart)}
                        disabled={busy !== null}
                    >
                        {t("daemonnotice.start_monitoring")}</Button>
                    <Button
                        variant="secondary"
                        onClick={() => run("check", onRecheck)}
                        disabled={busy !== null}
                    >
                        {t("daemonnotice.check_again")}</Button>
                </div>
                {error && (
                    <p role="alert" className="ah-banner">
                        {t("daemonnotice.could_not_start_the_daemon")}{error}
                    </p>
                )}
                <p style={footnote}>
                    {t("daemonnotice.start_monitoring_runs")}<code>{t("daemonnotice.agenthoundd")}</code> {t("daemonnotice.next_to_this_app_or_on_your")}<code> {t("daemonnotice.path")}</code>{t("daemonnotice.and_waits_for_its_socket_quitting_the_window_never_stops_it")}</p>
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
