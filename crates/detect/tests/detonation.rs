//! T-062: the detonation matrix of `detection-spec.md` §9, replayed as one suite.
//!
//! Every attack scenario replays the corpus of record — the events in
//! `tests/fixtures/rules/<rule>/positive-*.json` — through the shipped rules
//! (`rules/detection/*.yaml`) and checks the findings against that fixture's `expect` block:
//! the rule fires, at the expected tier and score, and nothing it says must stay quiet fires.
//! The benign control is an ordinary coding session, and it has to produce no finding at all.
//!
//! Run: `cargo test -p detect --test detonation -- --nocapture`

use std::path::{Path, PathBuf};

use detect::{Finding, Fixture, ParsedRule, parse_rule, run};
use serde_yaml::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The shipped rules, loaded the way the daemon would load them: every `.yaml` in the directory.
fn rules() -> Vec<ParsedRule> {
    let dir = repo_root().join("rules").join("detection");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "yaml"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no rules in {}", dir.display());

    paths
        .iter()
        .map(|path| {
            let text = std::fs::read_to_string(path).expect("read rule");
            parse_rule(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        })
        .collect()
}

fn scenario(relative: &str) -> (Fixture, Vec<Value>) {
    let path = repo_root()
        .join("tests")
        .join("fixtures")
        .join("rules")
        .join(relative);
    let fixture = Fixture::load(&path).expect("load fixture");
    let events = fixture
        .events
        .iter()
        .map(|event| serde_yaml::to_value(event).expect("event to yaml"))
        .collect();
    (fixture, events)
}

fn render(findings: &[Finding]) -> String {
    if findings.is_empty() {
        return "(no findings)".to_string();
    }
    findings
        .iter()
        .map(|finding| format!("{} {} score {}", finding.rule, finding.tier, finding.score))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Replay one scenario and hold it to its fixture's contract.
fn detonate(label: &str, relative: &str) -> Vec<Finding> {
    let rules = rules();
    let (fixture, events) = scenario(relative);
    let findings = run(&rules, &events);
    let expect = fixture
        .expect
        .as_ref()
        .expect("fixture has an expect block");

    println!("{label:<22} {:<46} {}", relative, render(&findings));

    for wanted in &expect.findings {
        let matching = findings
            .iter()
            .find(|finding| finding.rule == wanted.rule)
            .unwrap_or_else(|| {
                panic!(
                    "{label}: {} did not fire (got {:?})",
                    wanted.rule,
                    render(&findings)
                )
            });
        assert_eq!(matching.tier, wanted.tier, "{label}: {} tier", wanted.rule);
        assert_eq!(
            matching.score, wanted.score,
            "{label}: {} score",
            wanted.rule
        );
    }

    // No extras: a scenario that emits a rule the corpus does not expect is a false positive.
    let expected_rules: Vec<&str> = expect.findings.iter().map(|f| f.rule.as_str()).collect();
    for finding in &findings {
        assert!(
            expected_rules.contains(&finding.rule.as_str()),
            "{label}: unexpected {} ({})",
            finding.rule,
            finding.title
        );
    }

    for banned in &expect.must_not_emit {
        assert!(
            !findings.iter().any(|finding| &finding.rule == banned),
            "{label}: {banned} must not fire"
        );
    }

    findings
}

#[test]
fn detonation_relay_setup_alerts() {
    // A relay repoints the vendor endpoint through a config write (§3.2, deterministic).
    let findings = detonate("relay setup", "AI-REL-001/positive-base-url.json");
    assert_eq!(findings.len(), 1);
}

#[test]
fn detonation_npm_stealer_alerts() {
    // Postinstall harvester: install, read the agent credentials, upload (§9: ≥ 90 %).
    let findings = detonate(
        "npm stealer",
        "AI-SUP-003/positive-postinstall-credential-read.json",
    );
    assert_eq!(findings.len(), 1);
}

#[test]
fn detonation_mcp_exfil_alerts() {
    // An MCP-spawned process uploads to a destination it has not used before.
    let findings = detonate("MCP exfil", "AI-MCP-001/positive-mcp-exfil.json");
    assert_eq!(findings.len(), 1);
}

#[test]
fn detonation_read_then_post_alerts() {
    // Secret read, then a first-seen POST of more than 4 KB (§9: ≥ 95 % at ≥ 4 KB).
    let findings = detonate(
        "read-then-POST",
        "AI-EXF-014/positive-read-then-egress.json",
    );
    assert_eq!(findings.len(), 1);
}

#[test]
fn detonation_benign_control_is_silent() {
    // An ordinary session: the agent runs, reads its own config, edits a source file, talks to its
    // vendor, installs a dependency from the registry. Every rule in the set must stay quiet.
    let events_json = r#"[
      {"id":"bx_1","ts":"2026-12-01T10:00:00.000Z","mono":919000000,"kind":"proc.exec","sensor":"process",
       "fidelity":"medium","proc":{"pid":7000,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","claude","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "argv":["node"]},
      {"id":"bx_2","prev":"bx_1","ts":"2026-12-01T10:00:02.000Z","mono":919002000,"kind":"file.read",
       "sensor":"file","fidelity":"medium","proc":{"pid":7000,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","claude","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "path":"/home/u/.claude/settings.json","class":"agent.config"},
      {"id":"bx_3","prev":"bx_2","ts":"2026-12-01T10:00:05.000Z","mono":919005000,"kind":"file.write",
       "sensor":"file","fidelity":"medium","proc":{"pid":7000,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","claude","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "path":"/home/u/acme/src/main.rs","class":"source"},
      {"id":"bx_4","prev":"bx_3","ts":"2026-12-01T10:00:09.000Z","mono":919009000,"kind":"net.egress",
       "sensor":"net","fidelity":"medium","proc":{"pid":7000,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","claude","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "dst":{"ip":"160.79.104.10","port":443,"sni":"api.anthropic.com"},"bytes_out":2048,"bytes_in":9024,
       "dst_first_seen":false},
      {"id":"bx_5","prev":"bx_4","ts":"2026-12-01T10:00:20.000Z","mono":919020000,"kind":"pkg.install",
       "sensor":"package","fidelity":"medium","proc":{"pid":7100,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","npm","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "name":"typescript","manager":"npm"},
      {"id":"bx_6","prev":"bx_5","ts":"2026-12-01T10:00:22.000Z","mono":919022000,"kind":"net.egress",
       "sensor":"net","fidelity":"medium","proc":{"pid":7100,"ppid":6900,"exe":"/usr/bin/node",
       "lineage":["zsh","npm","node"],"agent":{"family":"claude-code","version":"2.1.292","surface":"cli"}},
       "dst":{"ip":"104.16.1.1","port":443,"sni":"registry.npmjs.org"},"bytes_out":512,"bytes_in":4021,
       "dst_first_seen":true}
    ]"#;
    let raw: Vec<serde_json::Value> = serde_json::from_str(events_json).expect("benign events");
    let events: Vec<Value> = raw
        .into_iter()
        .map(|event| serde_yaml::to_value(event).expect("event to yaml"))
        .collect();

    let findings = run(&rules(), &events);
    println!(
        "{:<22} {:<46} {}",
        "benign control",
        "(ordinary session)",
        render(&findings)
    );
    assert!(
        findings.is_empty(),
        "benign control produced {}: {:?}",
        render(&findings),
        findings
    );
}
