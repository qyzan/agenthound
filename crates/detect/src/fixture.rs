//! Fixture harness for detection rules — detection-spec §8.

use std::fs;
use std::path::{Path, PathBuf};

use agenthound_core::event::Event;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExpectedFinding {
    pub rule: String,
    pub tier: String,
    pub score: i64,
    #[serde(default)]
    pub channel: Option<String>,
    pub confidence: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Expect {
    #[serde(default)]
    pub findings: Vec<ExpectedFinding>,
    #[serde(default)]
    pub must_not_emit: Vec<String>,
    #[serde(default)]
    pub session_state: Option<String>,
    #[serde(default)]
    pub armed: Vec<String>,
    #[serde(default)]
    pub must_not_page: Option<bool>,
    #[serde(default)]
    pub assert: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fixture {
    pub schema: String,
    #[serde(default)]
    pub case: Option<String>,
    #[serde(default)]
    pub negative_for: Option<String>,
    #[serde(default)]
    pub profiles: Vec<String>,
    #[serde(default)]
    pub skip_in: Vec<String>,
    #[serde(default)]
    pub canaries: Option<serde_json::Value>,
    /// The settings a rule reads a decision from (`inventory.allow`, `detect.shadow_agents`),
    /// as the document holds them — a case that needs one names it here (T-215).
    #[serde(default)]
    pub settings: Option<serde_json::Value>,
    #[serde(default)]
    pub events: Vec<serde_json::Value>,
    #[serde(default)]
    pub expect: Option<Expect>,
}

#[derive(Debug, Clone)]
pub enum FixtureError {
    Io(String),
    Json(String),
    Schema(String),
    Event(String),
}

impl std::fmt::Display for FixtureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Json(e) => write!(f, "json: {e}"),
            Self::Schema(e) => write!(f, "schema: {e}"),
            Self::Event(e) => write!(f, "event: {e}"),
        }
    }
}

impl std::error::Error for FixtureError {}

impl Fixture {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, FixtureError> {
        let text =
            fs::read_to_string(path.as_ref()).map_err(|e| FixtureError::Io(e.to_string()))?;
        let fixture: Self =
            serde_json::from_str(&text).map_err(|e| FixtureError::Json(e.to_string()))?;
        fixture.validate()?;
        Ok(fixture)
    }

    pub fn validate(&self) -> Result<(), FixtureError> {
        if self.schema != "agenthound.fixture/v1" && self.schema != "agenthound.canaries/v1" {
            return Err(FixtureError::Schema(format!(
                "unknown schema: {}",
                self.schema
            )));
        }
        if self.schema == "agenthound.fixture/v1" {
            if self.case.is_none() {
                return Err(FixtureError::Schema("missing case".to_string()));
            }
            if self.profiles.is_empty() {
                return Err(FixtureError::Schema("missing profiles".to_string()));
            }
            for ev in &self.events {
                let _: Event = serde_json::from_value(ev.clone())
                    .map_err(|e| FixtureError::Event(e.to_string()))?;
            }
            if let Some(neg) = &self.negative_for
                && !neg.starts_with("AI-")
            {
                return Err(FixtureError::Schema("invalid negative_for".to_string()));
            }
            if let Some(exp) = &self.expect {
                for bad in &exp.must_not_emit {
                    // must_not_emit entries should be rule ids
                    if !bad.starts_with("AI-") {
                        return Err(FixtureError::Schema(format!(
                            "bad must_not_emit entry: {bad}"
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn runnable_profiles(&self) -> Vec<String> {
        self.profiles
            .iter()
            .filter(|p| !self.skip_in.contains(p))
            .cloned()
            .collect()
    }

    pub fn must_not_emit(&self) -> Vec<String> {
        self.expect
            .as_ref()
            .map(|e| e.must_not_emit.clone())
            .unwrap_or_default()
    }
}

pub fn load_fixtures(root: impl AsRef<Path>) -> Result<Vec<Fixture>, FixtureError> {
    let mut out = Vec::new();
    walk(root.as_ref(), &mut out)?;
    out.sort_by(|a, b| a.case.cmp(&b.case));
    Ok(out)
}

fn walk(dir: &Path, out: &mut Vec<Fixture>) -> Result<(), FixtureError> {
    if !dir.is_dir() {
        return Err(FixtureError::Io(format!(
            "not a directory: {}",
            dir.display()
        )));
    }
    for entry in fs::read_dir(dir).map_err(|e| FixtureError::Io(e.to_string()))? {
        let entry = entry.map_err(|e| FixtureError::Io(e.to_string()))?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("json") {
            // skip canaries? still load; validate handles.
            let f = Fixture::load(&path)?;
            out.push(f);
        }
    }
    Ok(())
}

pub fn load_all() -> Result<Vec<Fixture>, FixtureError> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("tests")
        .join("fixtures")
        .join("rules");
    load_fixtures(root)
}

// Aliases
pub type FixtureHarness = Vec<Fixture>;
pub fn discover(root: impl AsRef<Path>) -> Result<Vec<Fixture>, FixtureError> {
    load_fixtures(root)
}

// Compatibility helpers
pub fn validate_fixture(f: &Fixture) -> Result<(), FixtureError> {
    f.validate()
}
