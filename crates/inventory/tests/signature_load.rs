use std::path::PathBuf;

use inventory::{default_signatures, load_signatures};

#[test]
fn signature_loads_seventeen_families() {
    let sigs = default_signatures();
    assert_eq!(sigs.len(), 17, "expected seventeen seeded families");
    for s in &sigs {
        s.validate().unwrap();
        assert!(!s.family.is_empty());
    }
}

#[test]
fn signature_loads_from_rules_dir() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("rules")
        .join("agents");
    let sigs = load_signatures(&root).unwrap();
    assert_eq!(sigs.len(), 17);
    let claude = sigs.iter().find(|s| s.family == "claude-code").unwrap();
    assert!(claude.endpoints.contains(&"api.anthropic.com".to_string()));
    assert!(
        claude
            .credential_files
            .contains(&"~/.claude/.credentials.json".to_string())
    );
    assert!(claude.config_dirs.contains(&"~/.claude".to_string()));
}

#[test]
fn signature_rejects_unknown_key() {
    let bad = r#"
[family.x]
display = "X"
foo = "bar"
"#;
    assert!(inventory::parse_signatures(bad).is_err());
}
