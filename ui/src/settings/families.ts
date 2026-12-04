// The seeded agent families, as pickers for `inventory.allow` (T-140).
//
// A mirror of `rules/agents/*.toml`: the family id is the value written into the allowlist, the
// display name and the vendor-default config dirs are what the picker shows so a person can
// recognise the entry. The paths are display-only — choosing a family writes its id and nothing
// else, so nothing the scan reads changes. `tests/settings.test.tsx` compares this table with the
// TOML files, so a new signature cannot silently leave the picker behind.

export interface AgentFamily {
    /** Family id, exactly the `[family.<id>]` key and the value written into `inventory.allow`. */
    family: string;
    /** `display` from the signature. */
    display: string;
    /** `config_dirs` from the signature, `~`-relative; empty for a family with no config dir. */
    paths: string[];
}

export const AGENT_FAMILIES: AgentFamily[] = [
    { family: "aider", display: "Aider", paths: ["~/.aider"] },
    { family: "amp", display: "Amp", paths: ["~/.config/amp"] },
    { family: "antigravity", display: "Antigravity", paths: ["~/.gemini/antigravity-cli"] },
    { family: "claude-code", display: "Claude Code", paths: ["~/.claude"] },
    { family: "cline", display: "Cline", paths: ["~/.cline"] },
    { family: "codex", display: "Codex CLI", paths: ["~/.codex"] },
    { family: "copilot-cli", display: "GitHub Copilot CLI", paths: ["~/.copilot"] },
    { family: "crush", display: "Crush", paths: ["~/.config/crush"] },
    {
        family: "cursor",
        display: "Cursor",
        paths: ["~/.cursor", "~/.config/cursor", "~/Library/Application Support/Cursor"],
    },
    { family: "freebuff", display: "Freebuff", paths: ["~/.config/manicode"] },
    { family: "gemini-cli", display: "Gemini CLI", paths: ["~/.gemini"] },
    { family: "goose", display: "Goose", paths: ["~/.config/goose"] },
    { family: "kiro", display: "Kiro CLI", paths: ["~/.kiro"] },
    { family: "ollama", display: "Ollama", paths: [] },
    { family: "opencode", display: "OpenCode", paths: ["~/.config/opencode"] },
    { family: "qwen", display: "Qwen Code", paths: ["~/.qwen"] },
    {
        family: "windsurf",
        display: "Windsurf",
        paths: ["~/.codeium/windsurf", "~/Library/Application Support/Windsurf"],
    },
];

/** What one picker option says: the display name and the paths the signature expects. */
export function familyLabel(family: AgentFamily): string {
    return family.paths.length === 0
        ? `${family.display} — no config dir`
        : `${family.display} — ${family.paths.join(", ")}`;
}
