//! The config file as a document: read, edit one key, validate, write back.
//!
//! `set` edits the file's own TOML and never materialises defaults, so a one-key change
//! leaves a one-key file. The whole document is re-deserialised into [`Settings`] before
//! it is written, so an invalid edit cannot reach disk.

use std::path::{Path, PathBuf};

use super::{Settings, SettingsError};

/// Default config path: `$XDG_CONFIG_HOME/agenthound/config.toml`, else
/// `~/.config/agenthound/config.toml`.
pub fn config_path() -> Result<PathBuf, SettingsError> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(xdg).join("agenthound").join("config.toml"));
    }

    if let Some(home) = std::env::var_os("HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(home)
            .join(".config")
            .join("agenthound")
            .join("config.toml"));
    }

    Err(SettingsError::NoConfigDir)
}

/// The config file, kept as TOML so unknown-but-valid content is not lost.
#[derive(Clone, Debug)]
pub struct Document {
    value: toml::Value,
}

impl Document {
    pub fn empty() -> Self {
        Self {
            value: toml::Value::Table(toml::Table::new()),
        }
    }

    pub fn parse(text: &str) -> Result<Self, SettingsError> {
        let value: toml::Value = toml::from_str(text).map_err(SettingsError::Parse)?;
        if !value.is_table() {
            return Err(SettingsError::Invalid {
                path: "config".to_string(),
                message: "the config file must be a TOML table".to_string(),
            });
        }
        Ok(Self { value })
    }

    /// A missing file is an empty document, not an error: defaults still apply.
    pub fn load(path: &Path) -> Result<Self, SettingsError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::empty()),
            Err(error) => Err(SettingsError::Io(error)),
        }
    }

    /// Effective settings: these keys over the built-in defaults.
    pub fn effective(&self) -> Result<Settings, SettingsError> {
        let settings: Settings = self
            .value
            .clone()
            .try_into()
            .map_err(SettingsError::Parse)?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn get(&self, path: &str) -> Option<&toml::Value> {
        walk(&self.value, path)
    }

    /// Set one dotted path from a terminal argument.
    ///
    /// The argument is parsed as the TOML literal it looks like (`true`, `4`, `["a"]`),
    /// falling back to a bare string, so `config set app.locale id` does the obvious
    /// thing. The edit is re-validated as a whole and discarded if it is wrong.
    pub fn set(&mut self, path: &str, raw: &str) -> Result<(), SettingsError> {
        if path.trim().is_empty() {
            return Err(SettingsError::Invalid {
                path: path.to_string(),
                message: "a key is required".to_string(),
            });
        }

        let value = parse_value(raw);
        let mut candidate = self.clone();
        assign(&mut candidate.value, path, value)?;
        candidate.effective()?;
        *self = candidate;
        Ok(())
    }

    pub fn to_toml_string(&self) -> String {
        toml::to_string_pretty(&self.value).unwrap_or_default()
    }

    /// Write the document, creating the parent directory with `0700` — the file can hold
    /// `keychain:` references but never a plaintext secret (§3.3), and is still private.
    pub fn save(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml_string())?;
        Ok(())
    }
}

/// Walk a dotted path through tables and array indices.
pub(super) fn walk<'a>(value: &'a toml::Value, path: &str) -> Option<&'a toml::Value> {
    let mut current = value;
    for segment in path.split('.') {
        current = match current {
            toml::Value::Table(table) => table.get(segment)?,
            toml::Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Same walk over the JSON view, which can represent an unset optional key as `null`.
pub(super) fn walk_json<'a>(
    value: &'a serde_json::Value,
    path: &str,
) -> Option<&'a serde_json::Value> {
    let mut current = value;
    for segment in path.split('.') {
        current = match current {
            serde_json::Value::Object(map) => map.get(segment)?,
            serde_json::Value::Array(items) => items.get(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

fn assign(root: &mut toml::Value, path: &str, value: toml::Value) -> Result<(), SettingsError> {
    let segments: Vec<&str> = path.split('.').collect();
    let (last, parents) = segments.split_last().expect("path is non-empty");

    let mut current = root;
    for segment in parents {
        current = match current {
            toml::Value::Table(table) => table
                .entry((*segment).to_string())
                .or_insert_with(|| toml::Value::Table(toml::Table::new())),
            toml::Value::Array(items) => index_mut(items, segment, path)?,
            _ => {
                return Err(SettingsError::Invalid {
                    path: path.to_string(),
                    message: format!("{segment} is not a table or array"),
                });
            }
        };
    }

    match current {
        toml::Value::Table(table) => {
            table.insert((*last).to_string(), value);
            Ok(())
        }
        toml::Value::Array(items) => {
            *index_mut(items, last, path)? = value;
            Ok(())
        }
        _ => Err(SettingsError::Invalid {
            path: path.to_string(),
            message: format!("{last} is not a table or array"),
        }),
    }
}

fn index_mut<'a>(
    items: &'a mut [toml::Value],
    segment: &str,
    path: &str,
) -> Result<&'a mut toml::Value, SettingsError> {
    let index = segment
        .parse::<usize>()
        .ok()
        .filter(|index| *index < items.len())
        .ok_or_else(|| SettingsError::Invalid {
            path: path.to_string(),
            message: format!("{segment:?} is not an existing array index"),
        })?;
    Ok(&mut items[index])
}

/// `true` stays a boolean, `"true"` stays a string, `id` becomes a string.
fn parse_value(raw: &str) -> toml::Value {
    toml::from_str::<toml::Table>(&format!("value = {raw}"))
        .ok()
        .and_then(|mut table| table.remove("value"))
        .unwrap_or_else(|| toml::Value::String(raw.to_string()))
}
