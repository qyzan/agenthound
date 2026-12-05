// Which theme the window wears (`docs/desktop.md` §3): `app.theme` says dark, light or system, and
// the root's `data-theme` is what `theme.css` keys its custom properties on. Dark is the default,
// so a value the daemon does not recognise (or no value at all) still lands on dark.

import { daemonRequest } from "../ipc_client";
import type { ThemeName } from "./tokens";

/** `system` follows the desktop; an unknown value is not trusted into light. */
export function resolveTheme(choice: unknown, prefersDark: boolean): ThemeName {
    if (choice === "light") return "light";
    if (choice === "system") return prefersDark ? "dark" : "light";
    return "dark";
}

export function applyTheme(name: ThemeName, root: HTMLElement = document.documentElement): void {
    root.dataset.theme = name;
}

/** A `matchMedia` shaped like the browser's, or a test's stub. */
export type MediaQuery = (query: string) => MediaQueryList | undefined;

/** The real `matchMedia`, bound once so the effect's dependency stays stable. */
export const browserMedia: MediaQuery | undefined =
    typeof window !== "undefined" && typeof window.matchMedia === "function"
        ? (query: string) => window.matchMedia(query)
        : undefined;

/** Live following: `system` switches when the desktop does, not only at launch. */
export function watchSystemTheme(
    onChange: (prefersDark: boolean) => void,
    media: MediaQuery = browserMedia as MediaQuery,
): () => void {
    const list = media?.("(prefers-color-scheme: dark)");
    if (!list) return () => {};
    const listener = (event: MediaQueryListEvent) => onChange(event.matches);
    list.addEventListener("change", listener);
    return () => list.removeEventListener("change", listener);
}

/** `settings.get` → `app.theme`; tests pass their own. */
export async function loadThemeChoice(): Promise<unknown> {
    const snapshot = await daemonRequest<{ values: Record<string, unknown> }>("settings.get");
    return snapshot.values?.["app.theme"];
}
