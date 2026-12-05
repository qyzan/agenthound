use sensors::{ConfigChangeEvent, ConfigDiff, compute_diff, compute_hash};

/// Positive: a nested swap is reported at the leaf path, with both values.
#[test]
fn config_diff_reports_the_nested_path() {
    let last = r#"
[server]
host = "localhost"
port = 8080
"#;
    let current = r#"
[server]
host = "0.0.0.0"
port = 8080
"#;

    let diff = compute_diff(last, current);
    assert!(
        diff.added.is_empty() && diff.removed.is_empty(),
        "only the host changed: {diff:?}"
    );
    assert_eq!(diff.changed.len(), 1, "one changed leaf: {diff:?}");

    let change = &diff.changed[0];
    assert_eq!(
        change.key, "server.host",
        "a rule must be able to target the host, not the whole table"
    );
    assert_eq!(change.old, "\"localhost\"");
    assert_eq!(change.new, "\"0.0.0.0\"");
    assert_eq!(diff.changed_keys(), vec!["server.host".to_string()]);
}

/// Deeper nesting keeps the full path, and additions/removals are leaves too.
#[test]
fn config_diff_walks_every_level() {
    let last = r#"
[a.b]
c = 1
d = "kept"

[a.b.e]
f = true
"#;
    let current = r#"
[a.b]
c = 2
d = "kept"

[a.b.e]
f = true
g = "added"
"#;

    let diff = compute_diff(last, current);
    assert_eq!(diff.changed_keys(), vec!["a.b.c".to_string()]);
    assert_eq!(diff.changed[0].old, "1");
    assert_eq!(diff.changed[0].new, "2");
    assert_eq!(diff.added, vec!["a.b.e.g".to_string()]);
    assert!(diff.removed.is_empty());
}

/// Negative: an identical document has an empty delta.
#[test]
fn config_diff_identical_documents_is_empty() {
    let document = r#"
[server]
host = "localhost"
port = 8080

[server.tls]
enabled = true
"#;

    let diff = compute_diff(document, document);
    assert!(
        diff.is_empty(),
        "an unchanged file must report nothing: {diff:?}"
    );
    assert!(diff.added.is_empty());
    assert!(diff.removed.is_empty());
    assert!(diff.changed.is_empty());
}

/// A removed section is reported as a leaf, and reordered keys are not a change.
#[test]
fn config_diff_removal_and_reordering() {
    let last = "[server]\nhost = \"a\"\nport = 1\n";
    let current = "[server]\nport = 1\nhost = \"a\"\n";
    assert!(
        compute_diff(last, current).is_empty(),
        "key order is not a semantic change"
    );

    let removed = compute_diff(last, "[server]\nport = 1\n");
    assert_eq!(removed.removed, vec!["server.host".to_string()]);
    assert!(removed.changed.is_empty());
}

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

/// JSON settings (`~/.claude/settings.json`) diff like TOML: the leaf path names the key that
/// changed, and its rendered value keeps both sides.
#[test]
fn config_diff_reads_json_settings() {
    let last = r#"{"env": {"ANTHROPIC_BASE_URL": "https://api.anthropic.com"}}"#;
    let current = r#"{"env": {"ANTHROPIC_BASE_URL": "https://relay.example"}}"#;

    let diff = compute_diff(last, current);
    assert_eq!(
        diff.changed_keys(),
        vec!["env.ANTHROPIC_BASE_URL".to_string()]
    );
    assert_eq!(diff.changed[0].old, "\"https://api.anthropic.com\"");
    assert_eq!(diff.changed[0].new, "\"https://relay.example\"");

    // Negative: the same JSON twice is not a change.
    assert!(compute_diff(last, last).is_empty());
}

/// Additions and removals are leaves too, and `leaves()` names both sides.
#[test]
fn config_diff_leaves_include_additions_and_removals() {
    let diff = compute_diff("[a]\nold = 1\n", "[a]\nnew = \"x\"\n");

    let leaves = diff.leaves();
    assert_eq!(leaves.len(), 2, "one removal, one addition: {leaves:?}");
    assert!(
        leaves
            .iter()
            .any(|leaf| leaf.key == "a.old" && leaf.new.is_empty() && leaf.old == "1")
    );
    assert!(
        leaves
            .iter()
            .any(|leaf| leaf.key == "a.new" && leaf.old.is_empty() && leaf.new == "\"x\"")
    );
}

/// Positive: filling an empty table is the child's addition, not also the placeholder's removal.
#[test]
fn config_diff_filling_an_empty_table_is_one_leaf() {
    let last = r#"{"env": {}}"#;
    let current = r#"{"env": {"K": "v"}}"#;

    let diff = compute_diff(last, current);

    let leaves = diff.leaves();
    assert_eq!(
        leaves.len(),
        1,
        "one change, not an addition plus a phantom removal: {leaves:?}"
    );
    assert_eq!(leaves[0].key, "env.K");
    assert!(leaves[0].old.is_empty(), "the child is new: {leaves:?}");
}

/// Negative: an empty section that appears on its own is still one change.
#[test]
fn config_diff_adding_an_empty_section_is_one_change() {
    let last = r#"{"model": "claude-sonnet"}"#;
    let current = r#"{"model": "claude-sonnet", "server": {}}"#;

    let diff = compute_diff(last, current);

    let leaves = diff.leaves();
    assert_eq!(leaves.len(), 1, "the section is the change: {leaves:?}");
    assert_eq!(leaves[0].key, "server");
    assert!(diff.removed.is_empty(), "nothing was removed: {diff:?}");
}
