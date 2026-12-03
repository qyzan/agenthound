//! Fixture harness for detection rules (T-033).

use std::path::PathBuf;

use detect::load_fixtures;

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
