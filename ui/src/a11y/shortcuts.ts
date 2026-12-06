// The keyboard path and the shortcut sheet (`docs/desktop.md` §6): tray → open → list → incident →
// action, with `?` for the sheet. Everything here is data so the sheet, the docs and the test that
// guards the path read the same list.

import { t } from "../i18n/en";

export interface Shortcut {
    /** How it is pressed, as a person would describe it. */
    keys: string;
    action: string;
}

export const SHORTCUTS: Shortcut[] = [
    { keys: "?", action: t("shortcuts.open_this_shortcut_sheet") },
    { keys: "Escape", action: t("shortcuts.close_the_sheet_a_dialog_or_the_current_row") },
    { keys: "Tab / Shift+Tab", action: t("shortcuts.move_between_controls_focus_is_always_visible") },
    { keys: "Enter / Space", action: t("shortcuts.activate_the_focused_control") },
    { keys: "j / k", action: t("shortcuts.next_previous_row_in_the_timeline_or_incident_list") },
    { keys: "Ctrl+Shift+A", action: t("shortcuts.open_agenthound_from_anywhere_tray_open") },
];

/** The path §6 promises, in order: each step is what the keyboard lands on. */
export const KEYBOARD_PATH: string[] = [
    "Tray → Open (or Ctrl+Shift+A): the app window takes focus",
    "Activity: j / k or Tab to the episode row, Enter expands it",
    "Enter on the incident link opens the incident",
    "Tab to the remediation step, Enter runs the reversible action",
];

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
