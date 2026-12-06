// The keyboard path and the shortcut sheet (`docs/desktop.md` §6): tray → open → list → incident →
// action, with `?` for the sheet. Everything here is data so the sheet, the docs and the test that
// guards the path read the same list.

import { subscribeLocale, t } from "../i18n/en";

export interface Shortcut {
    /** How it is pressed, as a person would describe it. */
    keys: string;
    action: string;
}

function shortcutTable(): Shortcut[] {
    return [
        { keys: "?", action: t("shortcuts.open_this_shortcut_sheet") },
        { keys: "Escape", action: t("shortcuts.close_the_sheet_a_dialog_or_the_current_row") },
        { keys: "Tab / Shift+Tab", action: t("shortcuts.move_between_controls_focus_is_always_visible") },
        { keys: "Enter / Space", action: t("shortcuts.activate_the_focused_control") },
        { keys: "j / k", action: t("shortcuts.next_previous_row_in_the_timeline_or_incident_list") },
        { keys: "Ctrl+Shift+A", action: t("shortcuts.open_agenthound_from_anywhere_tray_open") },
    ];
}

/** The path §6 promises, in order: each step is what the keyboard lands on. */
function keyboardPathTable(): string[] {
    return [
        t("shortcuts.path_tray_open"),
        t("shortcuts.path_activity"),
        t("shortcuts.path_incident"),
        t("shortcuts.path_remediation"),
    ];
}

export let SHORTCUTS: Shortcut[] = shortcutTable();
export let KEYBOARD_PATH: string[] = keyboardPathTable();

/** `app.locale` changed: the sheet is read again in the new language. */
subscribeLocale(() => {
    SHORTCUTS = shortcutTable();
    KEYBOARD_PATH = keyboardPathTable();
});

interface EditableTarget {
    tagName?: string;
    isContentEditable?: boolean;
}

export interface HelpKeyEvent {
    key: string;
    ctrlKey?: boolean;
    metaKey?: boolean;
    altKey?: boolean;
    /** A DOM event target, or a plain `{ tagName }` in tests. */
    target?: EditableTarget | EventTarget | null;
}

const EDITABLE = new Set(["INPUT", "TEXTAREA", "SELECT"]);

/** `?` opens the sheet — except while typing into a field, where it is a question mark. */
export function isHelpKey(event: HelpKeyEvent): boolean {
    const target = event.target as EditableTarget | null | undefined;
    const tag = target?.tagName ?? "";
    if (EDITABLE.has(tag) || target?.isContentEditable) {
        return false;
    }
    return event.key === "?" && !event.ctrlKey && !event.metaKey && !event.altKey;
}
