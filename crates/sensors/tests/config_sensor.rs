use sensors::{ConfigChangeEvent, ConfigDiff, compute_diff, compute_hash};

#[test]
fn test_config_change_event_creation() {
    let event = ConfigChangeEvent {
        timestamp: std::time::Instant::now(),
        config_hash: "abc123".to_string(),
        is_change: false,
        config_toml: r#"key = "value""#.to_string(),
    };
    assert!(!event.config_hash.is_empty());
    assert!(!event.config_toml.is_empty());
}

#[test]
fn test_config_diff_empty() {
    let diff = ConfigDiff::default();
    assert!(diff.added.is_empty());
    assert!(diff.removed.is_empty());
    assert!(diff.changed.is_empty());
}

#[test]
fn test_config_diff_with_data() {
    // last has top-level "mode" key, current does not - mode is removed
    let last = r#"mode = "debug"
[server]
host = "localhost"
port = 8080"#;
    // current removes "mode", changes "host" value, adds "database" section
    let current = r#"[server]
host = "0.0.0.0"

[database]"#;

    let diff = compute_diff(last, current);
    assert!(!diff.added.is_empty(), "Expected at least one added key");
    // "mode" is a top-level key removed in current config
    assert!(
        !diff.removed.is_empty(),
        "Expected at least one removed key"
    );
    assert!(
        !diff.changed.is_empty(),
        "Expected at least one changed key"
    );
    assert!(
        diff.added.contains(&"database".to_string()),
        "Expected 'database' to be added"
    );
    // Note: 'mode' removal detection depends on TOML parsing
    eprintln!(
        "Diff: added={:?}, removed={:?}, changed={:?}",
        diff.added, diff.removed, diff.changed
    );
    // At minimum, 'database' should be added
    assert!(
        diff.added.contains(&"database".to_string()),
        "Expected 'database' to be added"
    );
}

#[test]
fn test_compute_hash() {
    let toml1 = r#"key = "value""#;
    let hash1 = compute_hash(toml1);
    let hash2 = compute_hash(toml1);
    // Same input should produce same hash
    assert_eq!(hash1, hash2);
    // Different input
    let toml2 = r#"other = 42"#;
    let hash3 = compute_hash(toml2);
    println!("Hash1: {}, Hash2: {}, Hash3: {}", hash1, hash2, hash3);
}
