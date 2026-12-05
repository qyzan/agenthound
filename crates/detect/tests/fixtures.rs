//! Fixture harness for detection rules (T-033).

use std::collections::BTreeSet;
use std::path::PathBuf;

use detect::{Fixture, load_fixtures};

#[test]
fn fixtures_load_and_validate() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");
    let fixtures = load_fixtures(&root).expect("load fixtures");
    assert!(!fixtures.is_empty(), "no fixtures loaded");

    for f in &fixtures {
        f.validate().expect("fixture validates");

        let runnable = f.runnable_profiles();
        for skipped in &f.skip_in {
            assert!(!runnable.contains(skipped));
        }

        if let Some(neg) = &f.negative_for {
            assert!(neg.starts_with("AI-"));
        }

        for bad in f.must_not_emit() {
            assert!(bad.starts_with("AI-"));
        }
    }
}

#[test]
fn fixtures_have_expected_findings() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");
    let fixtures = load_fixtures(&root).expect("load fixtures");

    for f in &fixtures {
        if f.schema == "agenthound.canaries/v1" {
            continue;
        }
        assert!(!f.events.is_empty(), "fixture {:?} has no events", f.case);
        assert!(
            f.expect.is_some(),
            "fixture {:?} has no expect block",
            f.case
        );
    }
}

#[test]
fn fixtures_cover_v01_rules() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");
    let fixtures = load_fixtures(&root).expect("load fixtures");

    let v01_rules = [
        "AI-REL-001",
        "AI-REL-002",
        "AI-EXF-014",
        "AI-EXF-020",
        "AI-SUP-003",
        "AI-CRED-002",
        "AI-MCP-001",
        "AI-CAN-001",
    ];

    for rule in &v01_rules {
        let has_fixture = fixtures.iter().any(|f| {
            f.case
                .as_ref()
                .map(|c| c.starts_with(rule))
                .unwrap_or(false)
        });
        assert!(has_fixture, "v0.1 rule {} has no fixture", rule);
    }
}

#[test]
fn fixtures_ai_can_002() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");
    let fixtures = load_fixtures(&root).expect("load fixtures");

    let can_002_fixtures: Vec<_> = fixtures
        .iter()
        .filter(|f| {
            f.case
                .as_ref()
                .map(|c| c.starts_with("AI-CAN-002"))
                .unwrap_or(false)
        })
        .collect();

    assert!(!can_002_fixtures.is_empty(), "no AI-CAN-002 fixtures found");

    for f in &can_002_fixtures {
        f.validate().expect("AI-CAN-002 fixture validates");
        assert!(
            !f.events.is_empty(),
            "AI-CAN-002 fixture {:?} has no events",
            f.case
        );
        assert!(
            f.expect.is_some(),
            "AI-CAN-002 fixture {:?} has no expect block",
            f.case
        );
    }
}

/// Rule id → does a shipped detector carry it?
///
/// The rules this card's log entry names as not built yet: their fixtures exist, their detector
/// does not, and until one lands they are reported as pending here rather than skipped.
const NOT_BUILT_YET: [&str; 0] = [];

/// Positive: every fixture of a rule the shipped set carries fires that rule through
/// `detect::run` — the same `shipped_detectors()` the daemon runs — at its expected tier and
/// score; every negative fixture stays silent (T-209).
///
/// `fixtures_cover_v01_rules` only checked that a file exists, so T-133 could lose a detector and
/// leave the suite green. A rule with no detector is printed as `pending: <RULE>` and counted:
/// the count has to equal `NOT_BUILT_YET`, so a rule that gains or loses a detector shows up here.
/// What a case lets the rules see: its canary registry plus the settings it names (T-215).
fn context_of(fixture: &Fixture, canaries: detect::CanaryRegistry) -> detect::RuleContext {
    let settings = fixture.settings.as_ref();
    let allowlist = settings
        .and_then(|settings| settings.get("inventory"))
        .and_then(|inventory| inventory.get("allow"))
        .and_then(|allow| allow.as_array())
        .map(|families| {
            families
                .iter()
                .filter_map(|family| family.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let flag_shadow_agents = settings
        .and_then(|settings| settings.get("detect"))
        .and_then(|detect| detect.get("shadow_agents"))
        .and_then(|policy| policy.as_str())
        .map(|policy| policy != "ignore")
        .unwrap_or(true);
    detect::RuleContext {
        canaries,
        agent_allowlist: allowlist,
        flag_shadow_agents,
    }
}

#[test]
fn fixtures_run_through_the_shipped_detectors() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");

    let shipped: BTreeSet<String> = detect::shipped_detectors()
        .iter()
        .map(|detector| detector.id().to_string())
        .collect();

    let mut rule_dirs: Vec<PathBuf> = std::fs::read_dir(&root)
        .expect("read the fixture root")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_dir())
        .collect();
    rule_dirs.sort();

    let mut pending: Vec<String> = Vec::new();
    let mut ran = 0usize;

    for dir in &rule_dirs {
        let rule = dir
            .file_name()
            .and_then(|name| name.to_str())
            .expect("a rule directory has a name")
            .to_string();

        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .expect("read a rule directory")
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("json"))
            .collect();
        files.sort();

        if !shipped.contains(&rule) {
            println!("pending: {rule} ({} fixtures)", files.len());
            pending.push(rule);
            continue;
        }

        let (mut positives, mut negatives) = (0usize, 0usize);
        for path in &files {
            let fixture = Fixture::load(path).expect("load fixture");
            if fixture.schema != "agenthound.fixture/v1" {
                // The registry a rule's cases share (`canaries.json`): data, not a case.
                continue;
            }
            let case = fixture.case.clone().expect("a fixture names its case");
            // §3.5: the canary rule matches this install's markers, so a case names the
            // registry file it planted them in.
            let canaries = match fixture.canaries.as_ref().and_then(|value| value.as_str()) {
                Some(name) => {
                    let text = std::fs::read_to_string(dir.join(name))
                        .expect("a fixture's canaries file is next to it");
                    let document: serde_json::Value =
                        serde_json::from_str(&text).expect("the registry parses");
                    detect::CanaryRegistry::from_json(&document)
                }
                None => detect::CanaryRegistry::new(),
            };
            let expect = fixture
                .expect
                .as_ref()
                .expect("a fixture has an expect block");
            let events: Vec<serde_yaml::Value> = fixture
                .events
                .iter()
                .map(|event| serde_yaml::to_value(event).expect("event to yaml"))
                .collect();
            let findings = detect::run_with(&events, &context_of(&fixture, canaries));
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("a fixture file has a stem");

            for bad in &expect.must_not_emit {
                assert!(
                    !findings.iter().any(|finding| &finding.rule == bad),
                    "{case}: {bad} must not fire, got {findings:?}"
                );
            }

            if stem.starts_with("positive-") {
                positives += 1;
                assert!(
                    !expect.findings.is_empty(),
                    "{case}: a positive case has to expect a finding"
                );
                for wanted in &expect.findings {
                    assert!(
                        findings.iter().any(|finding| {
                            finding.rule == wanted.rule
                                && finding.tier == wanted.tier
                                && finding.score == wanted.score
                        }),
                        "{case}: expected {} at {} score {}, got {findings:?}",
                        wanted.rule,
                        wanted.tier,
                        wanted.score
                    );
                }
            } else if stem.starts_with("negative-") {
                negatives += 1;
                // A negative case may still expect *another* rule — a read that is not a canary
                // hit is AI-EXF-014 (§3.5) — but never the rule it is negative for.
                assert!(
                    !expect.findings.iter().any(|wanted| wanted.rule == rule),
                    "{case}: a negative case cannot expect its own rule"
                );
                for wanted in &expect.findings {
                    assert!(
                        findings.iter().any(|finding| {
                            finding.rule == wanted.rule
                                && finding.tier == wanted.tier
                                && finding.score == wanted.score
                        }),
                        "{case}: expected {} at {} score {}, got {findings:?}",
                        wanted.rule,
                        wanted.tier,
                        wanted.score
                    );
                }
                assert!(
                    !findings.iter().any(|finding| finding.rule == rule),
                    "{case}: {rule} has a detector, so its negative case must stay silent: {findings:?}"
                );
            } else {
                panic!("{case}: a fixture is a positive or a negative case, not `{stem}`");
            }
            ran += 1;
        }

        assert!(
            positives >= 1 && negatives >= 1,
            "{rule}: both a positive and a negative fixture, got {positives}/{negatives}"
        );
    }

    println!(
        "ran {ran} fixtures through {} shipped detectors; pending: {pending:?}",
        shipped.len()
    );
    assert!(ran >= 8, "the shipped rules' fixtures all ran: {ran}");
    let want: Vec<String> = NOT_BUILT_YET.iter().map(|rule| rule.to_string()).collect();
    assert_eq!(
        pending, want,
        "a rule without a detector is listed in the output and counted here"
    );
}
