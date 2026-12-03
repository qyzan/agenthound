use std::collections::hash_map::DefaultHasher;

/// A config change event from the sensor-config module.
#[derive(Clone, Debug)]
pub struct ConfigChangeEvent {
    pub timestamp: std::time::Instant,
    /// Hash of the current config state
    pub config_hash: String,
    /// Whether this is a new config (first detection) or a change
    pub is_change: bool,
    /// The full config document as TOML string
    pub config_toml: String,
}

/// Semantic diff of config changes (what keys changed).
#[derive(Clone, Debug, Default)]
pub struct ConfigDiff {
    /// Keys that were added
    pub added: Vec<String>,
    /// Keys that were removed
    pub removed: Vec<String>,
    /// Keys that were modified
    pub changed: Vec<String>,
}

/// Compute SHA-256-like hash of config TOML string.
/// Uses DefaultHasher for change detection (extensible, not cryptographically hardened).
pub fn compute_hash(toml_str: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    toml_str.hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

/// Compute semantic diff between two TOML strings.
/// Returns added/removed/changed keys.
pub fn compute_diff(last_toml: &str, current_toml: &str) -> ConfigDiff {
    let last_table: toml::Value = match toml::from_str(last_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };
    let current_table: toml::Value = match toml::from_str(current_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };

    let mut diff = ConfigDiff::default();

    let last_keys = last_table
        .as_table()
        .map(|t| {
            t.keys()
                .cloned()
                .collect::<std::collections::HashSet<String>>()
        })
        .unwrap_or_default();
    let current_keys = current_table
        .as_table()
        .map(|t| {
            t.keys()
                .cloned()
                .collect::<std::collections::HashSet<String>>()
        })
        .unwrap_or_default();

    // Added keys (in current but not in last)
    for key in &current_keys {
        if !last_keys.contains(key) {
            diff.added.push(key.clone());
        }
    }

    // Removed keys (in last but not in current)
    for key in &last_keys {
        if !current_keys.contains(key) {
            diff.removed.push(key.clone());
        }
    }

    // Changed keys (in both but with different values)
    let common_keys = last_keys
        .intersection(&current_keys)
        .cloned()
        .collect::<std::collections::HashSet<String>>();
    for key in &common_keys {
        let last_val = last_table.get(key);
        let current_val = current_table.get(key);
        match (last_val, current_val) {
            (Some(last), Some(current)) if last != current => {
                diff.changed.push(key.clone());
            }
            _ => {}
        }
    }

    diff
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
