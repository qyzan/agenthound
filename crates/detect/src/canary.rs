//! The canary registry: the markers this install planted, and the one rule that reads them.
//!
//! §3.5's certainty comes from the marker's *distribution*, not from a heuristic: a random
//! 128-bit value that exists only in a decoy, seen inside a name or a plaintext body. The value
//! itself never reaches the store or an export (ADR-0002) — the rule matches against this
//! in-memory (and `0600` registry-file) copy and the event carries only what it saw.

use serde_json::Value;

/// `agenthound.canaries/v1`'s entries: `id` is what a row may name, `marker` is what a name or
/// a body may carry.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CanaryRegistry {
    canaries: Vec<(String, String)>,
}

impl CanaryRegistry {
    /// No markers: nothing can be certain, so the D1 rule stays silent.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse the registry file the canary sensor writes (`~/.local/share/agenthound/canaries.json`).
    pub fn from_json(document: &Value) -> Self {
        let canaries = document
            .get("canaries")
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter_map(|entry| {
                        let id = entry.get("id").and_then(Value::as_str)?;
                        let marker = entry.get("marker").and_then(Value::as_str)?;
                        Some((id.to_string(), marker.to_string()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self { canaries }
    }

    pub fn is_empty(&self) -> bool {
        self.canaries.is_empty()
    }

    /// The marker `name` carries as one whole label or hostname component — never as a part of
    /// one, so a lookalike (`x<marker>`, `<marker>-…`, `<marker>1`) is not a hit.
    pub fn marker_in<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        name.split(['.', '-', '/'])
            .find(|label| self.canaries.iter().any(|(_, marker)| marker == label))
    }

    /// Whether `name` carries a marker at all (the D1 rule only needs the yes).
    pub fn carries(&self, name: &str) -> bool {
        self.marker_in(name).is_some()
    }

    /// Whether `id` is a marker this install planted: a plaintext-capable sensor reports the
    /// marker's id, not the bytes it matched (ADR-0002).
    pub fn knows(&self, id: &str) -> bool {
        self.canaries.iter().any(|(known, _)| known == id)
    }
}
