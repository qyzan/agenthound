use serde::Deserialize;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Listen {
    pub port: u16,
    pub probe: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    pub family: String,
    #[serde(default)]
    pub display: Option<String>,
    #[serde(default)]
    pub vendor: Option<String>,
    #[serde(default)]
    pub surfaces: Vec<String>,
    #[serde(default)]
    pub binaries: Vec<String>,
    /// T-282: the `binaries` whose comm is too common to mean this agent on its own (`agent`).
    /// Such a process is this family only when its executable path matches `exe_paths`.
    #[serde(default)]
    pub generic_binaries: Vec<String>,
    /// T-282: install-location globs (`~` is the home, `*` matches any run of characters) a
    /// `generic_binaries` process must resolve under.
    #[serde(default)]
    pub exe_paths: Vec<String>,
    #[serde(default)]
    pub process_patterns: Vec<String>,
    #[serde(default)]
    pub config_dirs: Vec<String>,
    #[serde(default)]
    pub config_files: Vec<String>,
    #[serde(default)]
    pub credential_files: Vec<String>,
    #[serde(default)]
    pub env_markers: Vec<String>,
    #[serde(default)]
    pub endpoints: Vec<String>,
    #[serde(default)]
    pub auth_kinds: Vec<String>,
    #[serde(default)]
    pub version_cmd: Vec<String>,
    #[serde(default)]
    pub listen: Vec<Listen>,
}

#[derive(Debug, Clone)]
pub enum SignatureError {
    Io(String),
    Parse(String),
    Schema(String),
}

impl std::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "io: {e}"),
            Self::Parse(e) => write!(f, "parse: {e}"),
            Self::Schema(e) => write!(f, "schema: {e}"),
        }
    }
}

impl std::error::Error for SignatureError {}

impl Signature {
    pub fn validate(&self) -> Result<(), SignatureError> {
        if self.family.trim().is_empty() {
            return Err(SignatureError::Schema("missing family".to_string()));
        }
        if self.endpoints.is_empty() && self.listen.is_empty() {
            // endpoints may be empty for some, but require at least one signal
        }
        Ok(())
    }

    pub fn from_toml_str(text: &str) -> Result<Self, SignatureError> {
        // single-family top-level form
        let sig: Self = toml::from_str(text).map_err(|e| SignatureError::Parse(e.to_string()))?;
        sig.validate()?;
        Ok(sig)
    }

    pub fn parse_many(text: &str) -> Result<Vec<Self>, SignatureError> {
        let value: toml::Value =
            toml::from_str(text).map_err(|e| SignatureError::Parse(e.to_string()))?;
        let mut out = Vec::new();
        if let Some(table) = value.as_table() {
            if table.get("family").and_then(|v| v.as_str()).is_some() {
                let sig: Self =
                    toml::from_str(text).map_err(|e| SignatureError::Parse(e.to_string()))?;
                sig.validate()?;
                out.push(sig);
            } else if let Some(families) = table.get("family").and_then(|v| v.as_table()) {
                for (name, body) in families {
                    // merge top-level version/updated ignored; build a table
                    let mut t = toml::map::Map::new();
                    t.insert("family".to_string(), toml::Value::String(name.clone()));
                    if let Some(b) = body.as_table() {
                        for (k, v) in b {
                            t.insert(k.clone(), v.clone());
                        }
                    }
                    let v = toml::Value::Table(t);
                    let sig: Self = v
                        .try_into()
                        .map_err(|e: toml::de::Error| SignatureError::Parse(e.to_string()))?;
                    sig.validate()?;
                    out.push(sig);
                }
            } else {
                // maybe family table nested under "families"
                return Err(SignatureError::Schema("no family table found".to_string()));
            }
        }
        if out.is_empty() {
            return Err(SignatureError::Schema("no signatures parsed".to_string()));
        }
        Ok(out)
    }
}

/// T-282: the family a process belongs to, from its kernel `comm` and the executable path the
/// caller could read (`/proc/<pid>/exe`, else argv[0]). A comm no family lists is nobody's; a
/// comm a family lists as generic needs a path under that family's `exe_paths`, and a process
/// whose path is unknown is not claimed; any other listed comm matches by name alone.
pub fn match_agent_family(
    signatures: &[Signature],
    comm: &str,
    exe: Option<&str>,
    home: &Path,
) -> Option<String> {
    for signature in signatures {
        if !signature.binaries.iter().any(|binary| binary == comm) {
            continue;
        }
        if !signature
            .generic_binaries
            .iter()
            .any(|binary| binary == comm)
        {
            return Some(signature.family.clone());
        }
        let matches = exe.is_some_and(|exe| {
            signature
                .exe_paths
                .iter()
                .any(|pattern| glob_match(&expand_home(pattern, home), exe))
        });
        if matches {
            return Some(signature.family.clone());
        }
    }
    None
}

/// `true` when some family lists `comm` as generic, so a caller knows to read the path.
pub fn is_generic_comm(signatures: &[Signature], comm: &str) -> bool {
    signatures.iter().any(|signature| {
        signature
            .generic_binaries
            .iter()
            .any(|binary| binary == comm)
    })
}

fn expand_home(pattern: &str, home: &Path) -> String {
    match pattern.strip_prefix("~/") {
        Some(rest) => format!("{}/{rest}", home.display()),
        None => pattern.to_string(),
    }
}

/// Anchored glob where `*` matches any run of characters (path separators included).
fn glob_match(pattern: &str, text: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let (first, rest) = parts.split_first().expect("split yields one part");
    let Some(mut remaining) = text.strip_prefix(first) else {
        return false;
    };
    let Some((last, middle)) = rest.split_last() else {
        return remaining.is_empty();
    };
    for part in middle {
        match remaining.find(part) {
            Some(at) => remaining = &remaining[at + part.len()..],
            None => return false,
        }
    }
    remaining.ends_with(last)
}

pub fn load_signatures(path: impl AsRef<Path>) -> Result<Vec<Signature>, SignatureError> {
    let path = path.as_ref();
    if path.is_file() {
        let text = fs::read_to_string(path).map_err(|e| SignatureError::Io(e.to_string()))?;
        return parse_signatures(&text);
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(path).map_err(|e| SignatureError::Io(e.to_string()))? {
        let entry = entry.map_err(|e| SignatureError::Io(e.to_string()))?;
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            let sigs = load_signatures(&p)?;
            out.extend(sigs);
        }
    }
    out.sort_by(|a, b| a.family.cmp(&b.family));
    Ok(out)
}

pub fn parse_signatures(text: &str) -> Result<Vec<Signature>, SignatureError> {
    Signature::parse_many(text)
}

// embedded defaults
pub fn default_signatures() -> Vec<Signature> {
    const FILES: [&str; 17] = [
        include_str!("../../../rules/agents/claude-code.toml"),
        include_str!("../../../rules/agents/codex.toml"),
        include_str!("../../../rules/agents/cursor.toml"),
        include_str!("../../../rules/agents/ollama.toml"),
        include_str!("../../../rules/agents/aider.toml"),
        include_str!("../../../rules/agents/gemini-cli.toml"),
        include_str!("../../../rules/agents/antigravity.toml"),
        include_str!("../../../rules/agents/amp.toml"),
        include_str!("../../../rules/agents/cline.toml"),
        include_str!("../../../rules/agents/copilot-cli.toml"),
        include_str!("../../../rules/agents/crush.toml"),
        include_str!("../../../rules/agents/freebuff.toml"),
        include_str!("../../../rules/agents/goose.toml"),
        include_str!("../../../rules/agents/kiro.toml"),
        include_str!("../../../rules/agents/opencode.toml"),
        include_str!("../../../rules/agents/qwen.toml"),
        include_str!("../../../rules/agents/windsurf.toml"),
    ];
    let mut out = Vec::new();
    for f in FILES {
        out.extend(Signature::parse_many(f).unwrap_or_default());
    }
    out
}

// aliases
pub fn load(path: impl AsRef<Path>) -> Result<Vec<Signature>, SignatureError> {
    load_signatures(path)
}
pub fn load_all(path: impl AsRef<Path>) -> Result<Vec<Signature>, SignatureError> {
    load_signatures(path)
}

#[cfg(test)]
mod agent_match_tests {
    use super::*;

    fn family(comm: &str, exe: Option<&str>) -> Option<String> {
        match_agent_family(&default_signatures(), comm, exe, Path::new("/home/fake"))
    }

    #[test]
    fn agent_match_geoclue_demo_is_not_cursor() {
        assert_eq!(
            family("agent", Some("/usr/libexec/geoclue-2.0/demos/agent")),
            None
        );
        // A path that cannot be read is not claimed either.
        assert_eq!(family("agent", None), None);
    }

    #[test]
    fn agent_match_cursor_cli_install_is_cursor() {
        assert_eq!(
            family(
                "agent",
                Some("/home/fake/.local/share/cursor-agent/versions/1.0/agent")
            )
            .as_deref(),
            Some("cursor")
        );
        assert_eq!(
            family("cursor-agent", None).as_deref(),
            Some("cursor"),
            "a non-generic name still matches by comm"
        );
    }

    #[test]
    fn agent_match_claude_and_freebuff_by_comm() {
        for exe in [
            "/home/fake/.local/bin/claude",
            "/home/fake/.config/Claude/claude-code/2.1.0/abc123/claude",
        ] {
            assert_eq!(family("claude", Some(exe)).as_deref(), Some("claude-code"));
        }
        assert_eq!(
            family("freebuff", Some("/opt/Freebuff/freebuff")).as_deref(),
            Some("freebuff")
        );
    }
}
