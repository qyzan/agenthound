//! The detection entry point: an event stream in, findings out.
//!
//! The shipped set is eleven detectors (`crate::rules`, ADR-0008), fed every stored event in
//! stream order. Every firing is its own finding (T-150): merging firings of one rule would
//! hand the alert layer one incident whose evidence keeps growing, and a second relay in
//! another file would reuse the first incident's id (`detection-spec.md` §6).

use serde_yaml::Value;

use crate::canary::CanaryRegistry;
use crate::rules::{
    AgentEgress, CanaryEgress, CanaryUrl, ConfigRelay, CredentialRelay, CredentialStranger,
    Detector, PipeToShell, PostinstallHarvest, SecretThenEgress, ShadowAgent, VolumeUpload,
};

/// The shipped rule data (`rules/detection/*.toml`).
///
/// Embedded rather than read from disk: the daemon has no rule-bundle path yet
/// (`detection-spec.md` §8 step 6), so the four v0.1 rules travel with the code that ships them.
const SHIPPED_DATA: [&str; 11] = [
    include_str!("../../../rules/detection/AI-CAN-001.toml"),
    include_str!("../../../rules/detection/AI-CAN-002.toml"),
    include_str!("../../../rules/detection/AI-CRED-002.toml"),
    include_str!("../../../rules/detection/AI-INV-001.toml"),
    include_str!("../../../rules/detection/AI-INV-003.toml"),
    include_str!("../../../rules/detection/AI-EXF-014.toml"),
    include_str!("../../../rules/detection/AI-EXF-020.toml"),
    include_str!("../../../rules/detection/AI-MCP-001.toml"),
    include_str!("../../../rules/detection/AI-REL-001.toml"),
    include_str!("../../../rules/detection/AI-REL-002.toml"),
    include_str!("../../../rules/detection/AI-SUP-003.toml"),
];

/// The shipped detector set. A rule whose data does not parse is a build defect, not a runtime
/// condition: `cargo test -p detect` parses the same text.
pub fn shipped_detectors() -> Vec<Box<dyn Detector>> {
    shipped_detectors_with(&RuleContext::default())
}

/// The same set, with this install's markers and its shadow-agent policy (§5's allowlist).
pub fn shipped_detectors_with(context: &RuleContext) -> Vec<Box<dyn Detector>> {
    detectors_with_bundle(context, None).expect("a shipped rule's data must parse")
}

/// AI-REL-002's shipped lists the config sensor reads (T-259): `(endpoint_keys, vendor_marks)`.
/// The sensor reduces a credential value with these before any row exists, so they come from the
/// same TOML the rule loads rather than a second list in the sensor.
pub fn credential_relay_lists() -> (Vec<String>, Vec<String>) {
    let rule: CredentialRelay =
        toml::from_str(SHIPPED_DATA[9]).expect("AI-REL-002's shipped data must parse");
    (rule.endpoint_keys.clone(), rule.vendor_marks.clone())
}

/// The same set, with the rule data a verified bundle replaced (T-232, ADR-0011).
///
/// The detectors are the code this build shipped; the titles, tiers, scores and tuneable lists
/// inside them are the channel's. A bundle rule that does not parse refuses the whole bundle —
/// there is no half-applied detection set — and a rule the bundle does not mention keeps the data
/// it shipped with.
pub fn detectors_with_bundle(
    context: &RuleContext,
    bundle: Option<&crate::bundle::Bundle>,
) -> Result<Vec<Box<dyn Detector>>, crate::bundle::Refusal> {
    let canaries = context.canaries.clone();
    let policy = || (context.agent_allowlist.clone(), context.flag_shadow_agents);
    Ok(vec![
        Box::new(
            rule_data::<CanaryEgress>("AI-CAN-001", SHIPPED_DATA[0], bundle)?
                .with_canaries(canaries.clone()),
        ),
        Box::new(
            rule_data::<CanaryUrl>("AI-CAN-002", SHIPPED_DATA[1], bundle)?
                .with_canaries(canaries.clone()),
        ),
        Box::new(rule_data::<CredentialStranger>(
            "AI-CRED-002",
            SHIPPED_DATA[2],
            bundle,
        )?),
        Box::new(rule_data::<PipeToShell>(
            "AI-INV-001",
            SHIPPED_DATA[3],
            bundle,
        )?),
        Box::new(
            rule_data::<ShadowAgent>("AI-INV-003", SHIPPED_DATA[4], bundle)?
                .with_policy(policy().0, policy().1),
        ),
        Box::new(rule_data::<SecretThenEgress>(
            "AI-EXF-014",
            SHIPPED_DATA[5],
            bundle,
        )?),
        Box::new(rule_data::<VolumeUpload>(
            "AI-EXF-020",
            SHIPPED_DATA[6],
            bundle,
        )?),
        Box::new(rule_data::<AgentEgress>(
            "AI-MCP-001",
            SHIPPED_DATA[7],
            bundle,
        )?),
        Box::new(rule_data::<ConfigRelay>(
            "AI-REL-001",
            SHIPPED_DATA[8],
            bundle,
        )?),
        Box::new(rule_data::<CredentialRelay>(
            "AI-REL-002",
            SHIPPED_DATA[9],
            bundle,
        )?),
        Box::new(rule_data::<PostinstallHarvest>(
            "AI-SUP-003",
            SHIPPED_DATA[10],
            bundle,
        )?),
    ])
}

/// One rule's data: the bundle's text when it carries the rule, the shipped text otherwise.
fn rule_data<T>(
    id: &str,
    shipped: &'static str,
    bundle: Option<&crate::bundle::Bundle>,
) -> Result<T, crate::bundle::Refusal>
where
    T: for<'de> serde::Deserialize<'de>,
{
    let text = bundle
        .and_then(|bundle| bundle.rule_data(id))
        .unwrap_or(shipped);
    toml::from_str(text).map_err(|error| crate::bundle::Refusal::RuleData {
        id: id.to_string(),
        why: error.to_string(),
    })
}

/// What the install lets a rule see (T-215): the canary registry, the agent allowlist and
/// `detect.shadow_agents`. A rule that needs a user decision reads it here rather than guessing.
#[derive(Clone, Debug)]
pub struct RuleContext {
    pub canaries: CanaryRegistry,
    /// `inventory.allow` — the families the user approved. Empty means "not configured yet",
    /// which is never the same as "every agent is shadow" (the API says so too).
    pub agent_allowlist: Vec<String>,
    /// `detect.shadow_agents`: `flag` (the default) lets AI-INV-003 alert, `ignore` silences it.
    pub flag_shadow_agents: bool,
}

impl Default for RuleContext {
    fn default() -> Self {
        Self {
            canaries: CanaryRegistry::new(),
            agent_allowlist: Vec::new(),
            flag_shadow_agents: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    pub title: String,
    pub tier: String,
    pub severity: String,
    pub score: i64,
    /// Ids of the events that made this rule fire, in stream order. The alert envelope links
    /// these so the user can audit the decision (§7).
    pub evidence: Vec<String>,
}

/// Run the shipped detectors over the events, in stream order, and return one finding per
/// firing.
///
/// Two firings of the same rule are two findings: their evidence is what made each one fire, so
/// the alert layer can key an incident on it without a later firing rewriting the earlier id.
pub fn run(events: &[Value]) -> Vec<Finding> {
    run_with(events, &RuleContext::default())
}

/// The same run, with this install's context: no registry means no D1 canary finding (a rule
/// that cannot be certain must not claim certainty, §3.5), and no allowlist means no shadow
/// classification.
pub fn run_with(events: &[Value], context: &RuleContext) -> Vec<Finding> {
    run_with_bundle(events, context, None)
}

/// The same run, with the rule data a verified bundle replaced (T-232).
pub fn run_with_bundle(
    events: &[Value],
    context: &RuleContext,
    bundle: Option<&crate::bundle::Bundle>,
) -> Vec<Finding> {
    let mut detectors = match detectors_with_bundle(context, bundle) {
        Ok(detectors) => detectors,
        // A bundle that does not load is refused before a run is built; reaching here means the
        // caller skipped that check, and the shipped data is still a correct rule set.
        Err(_) => shipped_detectors_with(context),
    };
    run_with_detectors(events, &mut detectors)
}

/// One pass over the events with an already-built detector set, for callers that own the set.
pub fn run_with_detectors(events: &[Value], detectors: &mut [Box<dyn Detector>]) -> Vec<Finding> {
    let mut findings: Vec<Finding> = Vec::new();

    for event in events {
        for detector in detectors.iter_mut() {
            if let Some(finding) = detector.feed(event) {
                findings.push(finding);
            }
        }
    }

    findings
}
