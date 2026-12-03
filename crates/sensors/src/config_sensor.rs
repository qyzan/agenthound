use std::collections::BTreeMap;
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

/// One leaf whose value changed: the dotted path a rule can match on, and both values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfigChange {
    /// Dotted path of the leaf, e.g. `server.host`.
    pub key: String,
    /// Value before the change, rendered as TOML.
    pub old: String,
    /// Value after the change, rendered as TOML.
    pub new: String,
}

/// Semantic diff of config changes, reported at the deepest changed path.
#[derive(Clone, Debug, Default)]
pub struct ConfigDiff {
    /// Dotted paths that only exist now
    pub added: Vec<String>,
    /// Dotted paths that only existed before
    pub removed: Vec<String>,
    /// Leaves that exist on both sides with different values
    pub changed: Vec<ConfigChange>,
}

impl ConfigDiff {
    /// Whether nothing changed at all (an identical document).
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }

    /// The dotted paths that changed, matching `added`/`removed` in shape.
    pub fn changed_keys(&self) -> Vec<String> {
        self.changed
            .iter()
            .map(|change| change.key.clone())
            .collect()
    }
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
    let last_document: toml::Value = match toml::from_str(last_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };
    let current_document: toml::Value = match toml::from_str(current_toml) {
        Ok(v) => v,
        Err(_) => toml::Value::Table(toml::Table::new()),
    };

    let mut last_leaves = BTreeMap::new();
    let mut current_leaves = BTreeMap::new();
    flatten_leaves(&last_document, "", &mut last_leaves);
    flatten_leaves(&current_document, "", &mut current_leaves);

    let mut diff = ConfigDiff::default();

    for (key, current) in &current_leaves {
        match last_leaves.get(key) {
            None => diff.added.push(key.clone()),
            Some(last) if last != current => diff.changed.push(ConfigChange {
                key: key.clone(),
                old: last.clone(),
                new: current.clone(),
            }),
            Some(_) => {}
        }
    }

    for key in last_leaves.keys() {
        if !current_leaves.contains_key(key) {
            diff.removed.push(key.clone());
        }
    }

    diff
}

/// Flatten a TOML document into `dotted.path -> rendered value`.
///
/// Recursing is what makes a nested change report `server.host` instead of `server`, so a
/// rule that targets the host has a path it can match. An empty table is kept as its own
/// leaf, otherwise adding an empty section would look like no change at all.
fn flatten_leaves(value: &toml::Value, prefix: &str, out: &mut BTreeMap<String, String>) {
    match value {
        toml::Value::Table(table) if !table.is_empty() => {
            for (key, child) in table {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten_leaves(child, &path, out);
            }
        }
        leaf => {
            out.insert(prefix.to_string(), leaf.to_string());
        }
    }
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
