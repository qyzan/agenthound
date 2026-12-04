//! §7's posture score, as ADR-0010 settled it.
//!
//! Per agent, the weights below add up and cap at 100. A check whose input was not read stays
//! `false` and contributes 0: the band describes *observed* risk, not what we failed to look at.
//! The machine-wide figure is the worst agent's band and score (`"risky 52"`), `"ok 0"` for a
//! scanned home with no agents, and `"unknown"` before the first scan.

use serde::{Deserialize, Serialize};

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

impl PostureReport {
    /// What a scan can say today: the families it found, with no config-side input collected yet
    /// (ADR-0010 consequence), so each starts at 0 until that collector lands.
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
}
