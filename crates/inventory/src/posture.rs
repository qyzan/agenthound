//! §7's posture score, as ADR-0010 settled it.
//!
//! Per agent, the weights below add up and cap at 100. A check whose input was not read stays
//! `false` and contributes 0: the band describes *observed* risk, not what we failed to look at.
//! The machine-wide figure is the worst agent's band and score (`"risky 52"`), `"ok 0"` for a
//! scanned home with no agents, and `"unknown"` before the first scan.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::scan::Install;
use crate::signature::{Signature, default_signatures};

/// The nine §7 checks. Everything unknown is `false`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostureInputs {
    /// CLI/IDE with tool execution.
    pub shell_access: bool,
    /// `--dangerously-skip-permissions`, `--full-auto`.
    pub auto_approve: bool,
    /// `danger-full-access`, network in the write sandbox.
    pub sandbox_disabled: bool,
    /// No deny rule for `.env` in the current project.
    pub no_deny_rule: bool,
    /// Credential file world/group readable.
    pub loose_credential_mode: bool,
    /// Endpoint not in the family's set — the hijack indicator.
    pub foreign_endpoint: bool,
    /// Version older than 90 days.
    pub old_version: bool,
    /// MCP servers attached, 5 each up to 15.
    pub mcp_servers: u8,
    /// One key shared across families.
    pub shared_key: bool,
}

/// One agent's posture, as the scan recorded it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPosture {
    pub family: String,
    pub inputs: PostureInputs,
}

/// What a completed scan leaves behind for `status.get` (ADR-0010 decision 3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PostureReport {
    pub agents: Vec<AgentPosture>,
}

/// §7's weights, summed and capped at 100.
pub fn score(inputs: &PostureInputs) -> u32 {
    let mut total = 0u32;
    if inputs.shell_access {
        total += 20;
    }
    if inputs.auto_approve {
        total += 15;
    }
    if inputs.sandbox_disabled {
        total += 15;
    }
    if inputs.no_deny_rule {
        total += 10;
    }
    if inputs.loose_credential_mode {
        total += 10;
    }
    if inputs.foreign_endpoint {
        total += 25;
    }
    if inputs.old_version {
        total += 5;
    }
    total += u32::from(inputs.mcp_servers.min(3)) * 5;
    if inputs.shared_key {
        total += 10;
    }
    total.min(100)
}

/// §7's bands.
pub fn band(score: u32) -> &'static str {
    match score {
        0..=20 => "ok",
        21..=45 => "review",
        46..=70 => "risky",
        _ => "critical",
    }
}

/// `"<band> <score>"`, the one form `Status.posture` carries.
pub fn render_agent(agent: &AgentPosture) -> String {
    let score = score(&agent.inputs);
    format!("{} {score}", band(score))
}

impl PostureReport {
    /// The worst agent: highest score; a tie goes to the lexicographically smaller family so the
    /// answer cannot flap between runs.
    pub fn worst(&self) -> Option<&AgentPosture> {
        self.agents.iter().max_by(|left, right| {
            score(&left.inputs)
                .cmp(&score(&right.inputs))
                .then_with(|| right.family.cmp(&left.family))
        })
    }

    /// `"risky 52"` for the worst agent, `"ok 0"` when the scan found none.
    pub fn render(&self) -> String {
        self.worst()
            .map(render_agent)
            .unwrap_or_else(|| "ok 0".to_string())
    }
}

/// The machine-wide answer: `"unknown"` when no scan has ever been persisted.
pub fn render(report: Option<&PostureReport>) -> String {
    report
        .map(PostureReport::render)
        .unwrap_or_else(|| "unknown".to_string())
}

/// Read §7's config-side inputs for every family a scan found (T-142).
///
/// Everything here is a *read*: a missing or unreadable file leaves its check `false`, which
/// ADR-0010 decision 2 scores as 0. Only the families below have a config reader; the two
/// credential checks come from the signature, so they work for every family.
///
/// `old_version` stays `false`: the scan reports no version to date (T-013), so there is nothing to
/// compare against 90 days.
pub fn collect(home: &Path, installed: &[Install]) -> PostureReport {
    let signatures = default_signatures();
    let mut families: Vec<&str> = installed
        .iter()
        .filter_map(|install| install.family.as_deref())
        .collect();
    families.sort_unstable();
    families.dedup();

    let shared = shared_key_families(&credential_digests(home, &signatures));

    let agents = families
        .into_iter()
        .map(|family| {
            let mut inputs = PostureInputs::default();
            match family {
                "claude-code" => collect_claude(home, &mut inputs),
                "codex" => collect_codex(home, &mut inputs),
                _ => {}
            }
            if let Some(signature) = signatures.iter().find(|entry| entry.family == family) {
                inputs.loose_credential_mode = loose_credential_mode(home, signature);
            }
            inputs.shared_key = shared.contains(family);
            AgentPosture {
                family: family.to_string(),
                inputs,
            }
        })
        .collect();

    PostureReport { agents }
}

/// Claude Code keeps its permission-mode and deny rules in `~/.claude/settings.json`, and its MCP
/// servers elsewhere: user scope is the top-level `mcpServers` of `~/.claude.json` (project servers
/// live in `.mcp.json`, local scope under the project entry). `settings.json` has no `mcpServers`.
fn collect_claude(home: &Path, inputs: &mut PostureInputs) {
    if let Some(settings) = read_json(&home.join(".claude/settings.json")) {
        let permissions = &settings["permissions"];
        if let Some(mode) = permissions["defaultMode"].as_str() {
            // `bypassPermissions`, `dontAsk` and `auto` all run tools without the routine prompt.
            inputs.auto_approve = matches!(mode, "bypassPermissions" | "dontAsk" | "auto");
        }
        if let Some(rules) = permissions["deny"].as_array() {
            inputs.no_deny_rule = !rules
                .iter()
                .filter_map(|rule| rule.as_str())
                .any(|rule| rule.starts_with("Read(") && rule.contains(".env"));
        }
    }
    if let Some(state) = read_json(&home.join(".claude.json"))
        && let Some(servers) = state["mcpServers"].as_object()
    {
        inputs.mcp_servers = u8::try_from(servers.len()).unwrap_or(u8::MAX);
    }
}

/// Codex keeps both flags in `~/.codex/config.toml`. Sandboxing is off for `danger-full-access`,
/// through the named profile `:danger-full-access`, or when the workspace sandbox may write and
/// reach the network (§7: "network in write sandbox").
fn collect_codex(home: &Path, inputs: &mut PostureInputs) {
    let Ok(text) = std::fs::read_to_string(home.join(".codex/config.toml")) else {
        return;
    };
    let Ok(table) = toml::from_str::<toml::Table>(&text) else {
        return;
    };
    inputs.auto_approve = table
        .get("approval_policy")
        .and_then(|value| value.as_str())
        == Some("never");
    let sandbox = table.get("sandbox_mode").and_then(|value| value.as_str());
    let named = table
        .get("default_permissions")
        .and_then(|value| value.as_str());
    let network = table
        .get("sandbox_workspace_write")
        .and_then(|value| value.get("network_access"))
        .and_then(|value| value.as_bool());
    inputs.sandbox_disabled = sandbox == Some("danger-full-access")
        || named == Some(":danger-full-access")
        || network == Some(true);
}

fn read_json(path: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn expand_home(home: &Path, path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    }
}

fn credential_digest(home: &Path, signature: &Signature) -> Option<[u8; 32]> {
    signature
        .credential_files
        .iter()
        .map(|path| expand_home(home, path))
        .find(|path| path.is_file())
        .and_then(|path| std::fs::read(path).ok())
        .map(|bytes| Sha256::digest(&bytes).into())
}

fn credential_digests(home: &Path, signatures: &[Signature]) -> HashMap<[u8; 32], Vec<String>> {
    let mut by_digest: HashMap<[u8; 32], Vec<String>> = HashMap::new();
    for signature in signatures {
        if let Some(digest) = credential_digest(home, signature) {
            by_digest
                .entry(digest)
                .or_default()
                .push(signature.family.clone());
        }
    }
    by_digest
}

/// Families whose credential file is byte-identical to another family's: one key in two places.
fn shared_key_families(by_digest: &HashMap<[u8; 32], Vec<String>>) -> HashSet<String> {
    by_digest
        .values()
        .filter(|families| families.len() > 1)
        .flat_map(|families| families.iter().cloned())
        .collect()
}

fn loose_credential_mode(home: &Path, signature: &Signature) -> bool {
    signature
        .credential_files
        .iter()
        .map(|path| expand_home(home, path))
        .filter_map(|path| std::fs::metadata(path).ok())
        .any(|metadata| loose_permission_bits(&metadata))
}

#[cfg(unix)]
fn loose_permission_bits(metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o077 != 0
}

#[cfg(not(unix))]
fn loose_permission_bits(_metadata: &std::fs::Metadata) -> bool {
    false
}

impl PostureReport {
    /// The families a scan found, with every config-side input unset. `collect` is what a real
    /// scan uses; this stays for callers that only have names.
    pub fn from_families<'a>(families: impl IntoIterator<Item = &'a str>) -> Self {
        let mut agents: Vec<AgentPosture> = Vec::new();
        for family in families {
            if !agents.iter().any(|agent| agent.family == family) {
                agents.push(AgentPosture {
                    family: family.to_string(),
                    inputs: PostureInputs::default(),
                });
            }
        }
        agents.sort_by(|left, right| left.family.cmp(&right.family));
        Self { agents }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posture_score_uses_the_seven_weights() {
        let all = PostureInputs {
            shell_access: true,
            auto_approve: true,
            sandbox_disabled: true,
            no_deny_rule: true,
            loose_credential_mode: true,
            foreign_endpoint: true,
            old_version: true,
            mcp_servers: 9,
            shared_key: true,
        };
        // 20+15+15+10+10+25+5+15+10 = 125, capped.
        assert_eq!(score(&all), 100);
        assert_eq!(score(&PostureInputs::default()), 0);
    }

    #[test]
    fn posture_bands_follow_the_table() {
        assert_eq!(band(0), "ok");
        assert_eq!(band(20), "ok");
        assert_eq!(band(21), "review");
        assert_eq!(band(45), "review");
        assert_eq!(band(46), "risky");
        assert_eq!(band(70), "risky");
        assert_eq!(band(71), "critical");
        assert_eq!(band(100), "critical");
    }

    #[test]
    fn posture_worst_agent_wins_on_score_then_family() {
        let report = PostureReport {
            agents: vec![
                AgentPosture {
                    family: "cursor".to_string(),
                    inputs: PostureInputs {
                        shell_access: true,
                        ..PostureInputs::default()
                    },
                },
                AgentPosture {
                    family: "claude-code".to_string(),
                    inputs: PostureInputs {
                        shell_access: true,
                        foreign_endpoint: true,
                        mcp_servers: 1,
                        ..PostureInputs::default()
                    },
                },
            ],
        };
        assert_eq!(report.render(), "risky 50");
        assert_eq!(
            report.worst().map(|agent| agent.family.as_str()),
            Some("claude-code")
        );
    }

    #[test]
    fn posture_tie_goes_to_the_smaller_family() {
        let inputs = PostureInputs {
            shell_access: true,
            ..PostureInputs::default()
        };
        let report = PostureReport {
            agents: vec![
                AgentPosture {
                    family: "zed".to_string(),
                    inputs: inputs.clone(),
                },
                AgentPosture {
                    family: "aider".to_string(),
                    inputs,
                },
            ],
        };
        assert_eq!(
            report.worst().map(|agent| agent.family.as_str()),
            Some("aider")
        );
    }

    #[test]
    fn posture_renders_unknown_and_empty_reports() {
        assert_eq!(render(None), "unknown");
        assert_eq!(render(Some(&PostureReport::default())), "ok 0");
    }

    fn temp_home(name: &str) -> PathBuf {
        let home = std::env::temp_dir().join(format!("agenthound-posture-collect-{name}"));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        home
    }

    fn write(home: &Path, path: &str, body: &str) -> PathBuf {
        let full = home.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, body).unwrap();
        full
    }

    #[cfg(unix)]
    fn chmod(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn install(family: &str, home: &Path) -> Install {
        Install {
            family: Some(family.to_string()),
            path: home.to_path_buf(),
            ..Install::default()
        }
    }

    #[cfg(unix)]
    #[test]
    fn posture_collect_reads_the_config_files_it_names() {
        let home = temp_home("positive");
        write(
            &home,
            ".claude/settings.json",
            r#"{"permissions":{"defaultMode":"bypassPermissions","deny":["Bash(curl *)"]}}"#,
        );
        // MCP servers are not a `settings.json` key: user scope lives in `~/.claude.json`.
        write(
            &home,
            ".claude.json",
            r#"{"mcpServers":{"files":{},"browser":{}}}"#,
        );
        let claude_key = write(&home, ".claude/.credentials.json", "shared-secret");
        chmod(&claude_key, 0o644);
        write(
            &home,
            ".codex/config.toml",
            "approval_policy = \"never\"\nsandbox_mode = \"danger-full-access\"\n",
        );
        let codex_key = write(&home, ".codex/auth.json", "shared-secret");
        chmod(&codex_key, 0o600);

        let report = collect(
            &home,
            &[install("claude-code", &home), install("codex", &home)],
        );

        let claude = report
            .agents
            .iter()
            .find(|agent| agent.family == "claude-code")
            .expect("claude-code is in the report");
        assert_eq!(
            claude.inputs,
            PostureInputs {
                auto_approve: true,
                no_deny_rule: true,
                loose_credential_mode: true,
                mcp_servers: 2,
                shared_key: true,
                ..PostureInputs::default()
            }
        );
        // 15 + 10 + 10 + 2x5 + 10.
        assert_eq!(render_agent(claude), "risky 55");

        let codex = report
            .agents
            .iter()
            .find(|agent| agent.family == "codex")
            .expect("codex is in the report");
        assert_eq!(
            codex.inputs,
            PostureInputs {
                auto_approve: true,
                sandbox_disabled: true,
                shared_key: true,
                ..PostureInputs::default()
            }
        );
        assert_eq!(render_agent(codex), "review 40");
        assert_eq!(report.render(), "risky 55");
    }

    #[cfg(unix)]
    #[test]
    fn posture_collect_leaves_benign_configs_at_zero() {
        let home = temp_home("benign");
        write(
            &home,
            ".claude/settings.json",
            r#"{"permissions":{"defaultMode":"default","deny":["Read(./.env)","Read(./.env.*)"]}}"#,
        );
        write(&home, ".claude.json", r#"{"mcpServers":{}}"#);
        let claude_key = write(&home, ".claude/.credentials.json", "claude-only");
        chmod(&claude_key, 0o600);
        write(
            &home,
            ".codex/config.toml",
            "approval_policy = \"on-request\"\nsandbox_mode = \"workspace-write\"\n\n[sandbox_workspace_write]\nnetwork_access = false\n",
        );
        let codex_key = write(&home, ".codex/auth.json", "codex-only");
        chmod(&codex_key, 0o600);

        // `aider` has neither a reader nor a credential file: unread contributes 0, never a finding.
        let report = collect(
            &home,
            &[
                install("claude-code", &home),
                install("codex", &home),
                install("aider", &home),
            ],
        );
        assert_eq!(report.agents.len(), 3);
        for agent in &report.agents {
            assert_eq!(
                score(&agent.inputs),
                0,
                "{} should not be scored on a benign home",
                agent.family
            );
        }
        assert_eq!(report.render(), "ok 0");
    }

    #[cfg(unix)]
    #[test]
    fn posture_collect_treats_the_codex_named_profile_as_sandbox_off() {
        let home = temp_home("named-profile");
        write(
            &home,
            ".codex/config.toml",
            "default_permissions = \":danger-full-access\"\n",
        );
        let report = collect(&home, &[install("codex", &home)]);
        let codex = &report.agents[0];
        assert!(codex.inputs.sandbox_disabled);
        assert!(!codex.inputs.auto_approve);
    }
}
