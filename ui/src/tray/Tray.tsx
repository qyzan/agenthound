import React, { useState } from "react";

import { badgeCount, isPaused, PAUSE_CHOICES, trayTone, quitConfirmation } from "./model";
import type { OpenIncident, PauseMinutes, TrayFacts } from "./model";
import { t } from "../i18n/en";

// `docs/desktop.md` §4: the icon, its badge and the menu. The native tray is Tauri's; this is the
// model it renders, kept here so the behaviour is testable without a display.

export interface TrayProps {
    facts: TrayFacts;
    incidents: OpenIncident[];
    trayEnabled: boolean;
    onOpen: () => void;
    onSnooze: () => void;
    onPause: (minutes: PauseMinutes) => void;
    onResume: () => void;
    onCutCord: () => void;
    onQuit: () => void;
}

export function Tray({
    facts,
    incidents,
    trayEnabled,
    onOpen,
    onSnooze,
    onPause,
    onResume,
    onCutCord,
    onQuit,
}: TrayProps) {
    const [choosingPause, setChoosingPause] = useState(false);
    const [confirmingQuit, setConfirmingQuit] = useState(false);
    const tone = trayTone(facts);
    const badge = badgeCount(incidents);
    const paused = isPaused(facts.pausedUntil, facts.now);

    if (!trayEnabled) {
        return (
            <div role="note" style={{ padding: "0.75rem", fontSize: "0.85rem", color: "#555" }}>
                {t("tray.tray_is_off_launch_on_demand_closing_the_window_quits_the_app_and_frees")}</div>
        );
    }

    return (
        <div style={{ fontFamily: "system-ui", fontSize: "0.85rem" }}>
            <span role="img" aria-label={t("app.tray_tone", { tone })} data-tone={tone} style={{ fontSize: "1.25rem" }}>
                {tone === "red" ? "🔴" : tone === "amber" ? "🟠" : "⚪"}
            </span>
            {badge > 0 && (
                <span aria-label={t("tray.count_open_incidents", { count: badge })} style={badgeStyle}>
                    {badge}
                </span>
            )}

            {paused && (
                <div style={{ margin: "0.25rem 0" }}>
                    {t("tray.paused")}{Math.ceil(((facts.pausedUntil ?? 0) - facts.now) / 60_000)} {t("tray.min_left_resumes_itself")}{" "}
                    <button onClick={onResume} style={linkStyle}>
                        {t("tray.resume")}</button>
                </div>
            )}

            <ul style={{ listStyle: "none", padding: 0, margin: "0.25rem 0" }}>
                <li>
                    <button onClick={onOpen} style={linkStyle}>
                        {t("tray.open")}</button>
                </li>
                <li>
                    <button onClick={onSnooze} style={linkStyle}>
                        {t("tray.snooze_1_h")}</button>
                </li>
                <li>
                    <button onClick={() => setChoosingPause(current => !current)} style={linkStyle}>
                        {t("tray.pause_monitoring")}</button>
                    {choosingPause && (
                        <span style={{ marginLeft: "0.5rem" }}>
                            {PAUSE_CHOICES.map(minutes => (
                                <button
                                    key={minutes}
                                    aria-label={t("tray.pause_minutes_minutes", { minutes })}
                                    onClick={() => {
                                        onPause(minutes);
                                        setChoosingPause(false);
                                    }}
                                    style={linkStyle}
                                >
                                    {minutes < 60
                                        ? t("tray.minutes_m", { minutes })
                                        : t("tray.minutes_h", { minutes: minutes / 60 })}
                                </button>
                            ))}
                        </span>
                    )}
                </li>
                <li>
                    <button onClick={onCutCord} style={linkStyle}>
                        {t("tray.cut_the_cord")}</button>
                </li>
                <li>
                    <button onClick={() => setConfirmingQuit(true)} style={linkStyle}>
                        {t("tray.quit")}</button>
                </li>
            </ul>

            {confirmingQuit && (
                <div role="dialog" aria-label={t("tray.quit_confirmation")} style={dialog}>
                    <p style={{ marginTop: 0 }}>{quitConfirmation()}</p>
                    <button
                        onClick={() => {
                            setConfirmingQuit(false);
                            onQuit();
                        }}
                    >
                        {t("tray.quit_the_app")}</button>{" "}
                    <button onClick={() => setConfirmingQuit(false)}>{t("tray.cancel")}</button>
                </div>
            )}
        </div>
    );
}

const linkStyle: React.CSSProperties = {
    background: "none",
    border: "none",
    color: "#007bff",
    cursor: "pointer",
    padding: 0,
    fontSize: "0.85rem",
};
const badgeStyle: React.CSSProperties = {
    marginLeft: "0.25rem",
    padding: "0 0.3rem",
    borderRadius: "0.6rem",
    background: "#dc3545",
    color: "white",
    fontSize: "0.75rem",
};
const dialog: React.CSSProperties = {
    border: "1px solid #dee2e6",
    borderRadius: "0.25rem",
    padding: "0.5rem",
    marginTop: "0.25rem",
};
