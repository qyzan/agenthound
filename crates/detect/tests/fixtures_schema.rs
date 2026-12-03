use std::path::PathBuf;

use detect::load_fixtures;

#[test]
fn fixtures_schema() {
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

        // honour skip_in: skipped profiles never in runnable set
        let runnable = f.runnable_profiles();
        for skipped in &f.skip_in {
            assert!(!runnable.contains(skipped));
        }

        // negative_for, when present, names a rule
        if let Some(neg) = &f.negative_for {
            assert!(neg.starts_with("AI-"));
        }

        // must_not_emit entries are honoured as rule ids
        for bad in f.must_not_emit() {
            assert!(bad.starts_with("AI-"));
        }
    }

    // canaries file present
    assert!(
        fixtures
            .iter()
            .any(|f| f.schema == "agenthound.canaries/v1")
    );
}
