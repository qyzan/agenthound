// The seeded agent families, as pickers for `inventory.allow` (T-140).
//
// A mirror of `rules/agents/*.toml`: the family id is the value written into the allowlist, the
// display name and the vendor-default config dirs are what the picker shows so a person can
// recognise the entry. The paths are display-only — choosing a family writes its id and nothing
// else, so nothing the scan reads changes. `tests/settings.test.tsx` compares this table with the
// TOML files, so a new signature cannot silently leave the picker behind.

import { subscribeLocale, t } from "../i18n/en";

export interface AgentFamily {
    /** Family id, exactly the `[family.<id>]` key and the value written into `inventory.allow`. */
    family: string;
    /** `display` from the signature. */
    display: string;
    /** `config_dirs` from the signature, `~`-relative; empty for a family with no config dir. */
    paths: string[];
}

function familyTable(): AgentFamily[] {
    return [
        { family: "aider", display: t("settings.aider"), paths: ["~/.aider"] },
        { family: "amp", display: t("settings.amp"), paths: ["~/.config/amp"] },
        { family: "antigravity", display: t("settings.antigravity"), paths: ["~/.gemini/antigravity-cli"] },
        { family: "claude-code", display: t("settings.claude_code_2"), paths: ["~/.claude"] },
        { family: "cline", display: t("settings.cline"), paths: ["~/.cline"] },
        { family: "codex", display: t("settings.codex_cli"), paths: ["~/.codex"] },
        { family: "copilot-cli", display: t("settings.github_copilot_cli"), paths: ["~/.copilot"] },
        { family: "crush", display: t("settings.crush"), paths: ["~/.config/crush"] },
        {
            family: "cursor",
            display: t("settings.cursor"),
            paths: ["~/.cursor", "~/.config/cursor", "~/Library/Application Support/Cursor"],
        },
        { family: "freebuff", display: t("settings.freebuff"), paths: ["~/.config/manicode"] },
        { family: "gemini-cli", display: t("settings.gemini_cli"), paths: ["~/.gemini"] },
        { family: "goose", display: t("settings.goose"), paths: ["~/.config/goose"] },
        { family: "kiro", display: t("settings.kiro_cli"), paths: ["~/.kiro"] },
        { family: "ollama", display: t("settings.ollama"), paths: [] },
        { family: "opencode", display: t("settings.opencode"), paths: ["~/.config/opencode"] },
        { family: "qwen", display: t("settings.qwen_code"), paths: ["~/.qwen"] },
        {
            family: "windsurf",
            display: t("settings.windsurf"),
            paths: ["~/.codeium/windsurf", "~/Library/Application Support/Windsurf"],
        },
    ];
}

export let AGENT_FAMILIES: AgentFamily[] = familyTable();

/** `app.locale` changed: the pickers' display names are read again in the new language. */
subscribeLocale(() => {
    AGENT_FAMILIES = familyTable();
});

/** What one picker option says: the display name and the paths the signature expects. */
export function familyLabel(family: AgentFamily): string {
    return family.paths.length === 0
        ? `${family.display} — ${t("settings.family_no_config_dir")}`
        : `${family.display} — ${family.paths.join(", ")}`;
}
