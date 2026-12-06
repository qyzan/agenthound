// T-285: the window has no native title bar (`decorations: false`), so the nav carries the three
// window buttons and the edge hit areas that keep the window resizable on Wayland. In a plain
// browser (and in the tests) there is no shell, so every call is a guarded no-op.

import { getCurrentWindow } from "@tauri-apps/api/window";
import React, { useState } from "react";

import { t } from "../i18n/en";
import { inShell } from "../ipc_client";

type ResizeDirection =
    | "North"
    | "South"
    | "East"
    | "West"
    | "NorthEast"
    | "NorthWest"
    | "SouthEast"
    | "SouthWest";

const EDGES: ResizeDirection[] = [
    "North",
    "South",
    "East",
    "West",
    "NorthEast",
    "NorthWest",
    "SouthEast",
    "SouthWest",
];

/** Runs `action` against the native window; nothing happens outside the shell. */
function onWindow(action: (w: ReturnType<typeof getCurrentWindow>) => Promise<unknown>): void {
    if (!inShell()) return;
    void action(getCurrentWindow()).catch(() => {});
}

export function WindowControls() {
    const [maximised, setMaximised] = useState(false);
    const toggle = () =>
        onWindow(async w => {
            await w.toggleMaximize();
            setMaximised(await w.isMaximized());
        });
    return (
        <div className="ah-winctl" role="group" aria-label={t("app.window_controls")}>
            <button
                type="button"
                className="ah-winbtn"
                aria-label={t("app.win_minimise")}
                onClick={() => onWindow(w => w.minimize())}
            >
                <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1 5h8" /></svg>
            </button>
            <button
                type="button"
                className="ah-winbtn"
                aria-label={maximised ? t("app.win_restore") : t("app.win_maximise")}
                onClick={toggle}
            >
                <svg viewBox="0 0 10 10" aria-hidden="true">
                    {maximised ? <path d="M3 3V1h6v6H7M1 3h6v6H1z" /> : <path d="M1.5 1.5h7v7h-7z" />}
                </svg>
            </button>
            <button
                type="button"
                className="ah-winbtn ah-winbtn-close"
                aria-label={t("app.win_close")}
                onClick={() => onWindow(w => w.close())}
            >
                <svg viewBox="0 0 10 10" aria-hidden="true"><path d="M1.5 1.5l7 7M8.5 1.5l-7 7" /></svg>
            </button>
        </div>
    );
}

/** Thin invisible hit areas on the edges and corners: a window without decorations is otherwise
 * not resizable on Wayland. Rendered only inside the shell. */
export function ResizeEdges() {
    if (!inShell()) return null;
    return (
        <>
            {EDGES.map(direction => (
                <div
                    key={direction}
                    className={`ah-edge ah-edge-${direction.toLowerCase()}`}
                    data-resize={direction}
                    aria-hidden="true"
                    onMouseDown={event => {
                        if (event.button !== 0) return;
                        onWindow(w => w.startResizeDragging(direction));
                    }}
                />
            ))}
        </>
    );
}
