// The keyboard path and the shortcut sheet (`docs/desktop.md` §6): tray → open → list → incident →
// action, with `?` for the sheet. Everything here is data so the sheet, the docs and the test that
// guards the path read the same list.

export interface Shortcut {
    /** How it is pressed, as a person would describe it. */
    keys: string;
    action: string;
}

export const SHORTCUTS: Shortcut[] = [
    { keys: "?", action: "Open this shortcut sheet" },
    { keys: "Escape", action: "Close the sheet, a dialog, or the current row" },
    { keys: "Tab / Shift+Tab", action: "Move between controls; focus is always visible" },
    { keys: "Enter / Space", action: "Activate the focused control" },
    { keys: "j / k", action: "Next / previous row in the timeline or incident list" },
    { keys: "Ctrl+Shift+A", action: "Open agenthound from anywhere (tray → Open)" },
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
