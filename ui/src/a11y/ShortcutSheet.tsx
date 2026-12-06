import React, { useEffect, useRef, useState } from "react";

import { isHelpKey, KEYBOARD_PATH, SHORTCUTS } from "./shortcuts";
import { t } from "../i18n/en";

// §6: `?` opens a documented sheet, focus stays visible, Escape closes. The sheet is a dialog so a
// screen reader announces it, and it hands focus back to whatever had it before.

export function ShortcutSheet({ onClose }: { onClose: () => void }) {
    const closeRef = useRef<HTMLButtonElement>(null);

    useEffect(() => {
        closeRef.current?.focus();
    }, []);

    useEffect(() => {
        const onKey = (event: KeyboardEvent) => {
            if (event.key === "Escape") {
                event.preventDefault();
                onClose();
            }
        };
        window.addEventListener("keydown", onKey);
        return () => window.removeEventListener("keydown", onKey);
    }, [onClose]);

    return (
        <div
            role="dialog"
            aria-modal="true"
            aria-label={t("shortcutsheet.keyboard_shortcuts")}
            style={{
                position: "fixed",
                inset: 0,
                background: "rgba(0,0,0,0.4)",
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                padding: "1rem",
            }}
        >
            <div
                style={{
                    background: "white",
                    borderRadius: "0.5rem",
                    padding: "1.5rem",
                    maxWidth: "40rem",
                    width: "100%",
                    maxHeight: "90vh",
                    overflowY: "auto",
                }}
            >
                <h2 style={{ fontSize: "1.25rem", marginBottom: "0.75rem" }}>{t("shortcutsheet.keyboard")}</h2>
                <p style={{ fontSize: "0.9rem", color: "#444" }}>
                    {t("shortcutsheet.everything_the_app_does_can_be_done_without_a_pointer")}</p>

                <h3 style={{ fontSize: "1rem", margin: "1rem 0 0.5rem" }}>{t("shortcutsheet.triage_path")}</h3>
                <ol style={{ paddingLeft: "1.25rem", fontSize: "0.9rem" }}>
                    {KEYBOARD_PATH.map(step => (
                        <li key={step}>{step}</li>
                    ))}
                </ol>

                <h3 style={{ fontSize: "1rem", margin: "1rem 0 0.5rem" }}>{t("shortcutsheet.keys")}</h3>
                <dl style={{ display: "grid", gridTemplateColumns: "auto 1fr", gap: "0.35rem 1rem", fontSize: "0.9rem" }}>
                    {SHORTCUTS.map(shortcut => (
                        <React.Fragment key={shortcut.keys}>
                            <dt>
                                <code>{shortcut.keys}</code>
                            </dt>
                            <dd style={{ margin: 0 }}>{shortcut.action}</dd>
                        </React.Fragment>
                    ))}
                </dl>

                <button ref={closeRef} onClick={onClose} style={{ marginTop: "1.25rem" }}>
                    {t("shortcutsheet.close")}</button>
            </div>
        </div>
    );
}

/** Mount once at the app root: owns the `?` binding and the sheet. */
export function HelpShortcut() {
    const [open, setOpen] = useState(false);
    const restoreTo = useRef<Element | null>(null);

    useEffect(() => {
        const onKey = (event: KeyboardEvent) => {
            if (!isHelpKey(event)) return;
            event.preventDefault();
            restoreTo.current = document.activeElement;
            setOpen(true);
        };
        window.addEventListener("keydown", onKey);
        return () => window.removeEventListener("keydown", onKey);
    }, []);

    const close = () => {
        setOpen(false);
        const back = restoreTo.current as HTMLElement | null;
        if (back && typeof back.focus === "function") back.focus();
    };

    return open ? <ShortcutSheet onClose={close} /> : null;
}
