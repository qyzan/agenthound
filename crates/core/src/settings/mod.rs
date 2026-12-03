//! One typed settings schema — ARCHITECTURE §11.4, `docs/desktop.md` §3.
//!
//! The config file, `agenthound config set`, and the app are three views of this type;
//! there is no GUI-only state. Every backing key named in `docs/desktop.md` §3 exists
//! here, nests exactly as its dotted path says, and rejects unknown keys so a typo is a
//! validation error rather than a silent no-op.
//!
//! Deliberately absent: `storage.reset` and `prevent.wrapper` are actions/status, not
//! stored settings, and the v0.3 protection keys land with their card (ADR-0004).

mod document;

pub use document::{Document, config_path};

use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The whole effective configuration.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub app: App,
    pub scope: Scope,
    pub detect: Detect,
    pub inventory: Inventory,
    pub sensors: Sensors,
    pub canary: Canary,
    pub alerts: Alerts,
    pub storage: Storage,
    pub rules: Rules,
}

impl Settings {
    /// Built-in defaults: what applies before any file is read.
    pub fn defaults() -> Self {
        Self::default()
    }

    /// Parse a config file. Missing keys keep their default; unknown keys and invalid
    /// values are errors (§3.1 rule 3: the same schema the daemon loads).
    pub fn from_toml_str(text: &str) -> Result<Self, SettingsError> {
        let settings: Self = toml::from_str(text).map_err(SettingsError::Parse)?;
        settings.validate()?;
        Ok(settings)
    }

    pub fn to_toml_string(&self) -> Result<String, SettingsError> {
        toml::to_string_pretty(self).map_err(SettingsError::Serialize)
    }

    /// JSON Schema for the app and for editors, generated from the same type.
    pub fn json_schema() -> serde_json::Value {
        serde_json::to_value(schemars::schema_for!(Settings))
            .expect("a schema is always serialisable")
    }

    pub fn json_schema_pretty() -> Result<String, SettingsError> {
        serde_json::to_string_pretty(&Self::json_schema()).map_err(SettingsError::Schema)
    }

    /// Effective value at a dotted path (`alerts.sinks.0.type`). Numeric segments index
    /// arrays. `None` means the key does not exist; `Some(Null)` means it exists and is
    /// unset — TOML has no null, so `config show` omits those keys.
    pub fn get(&self, path: &str) -> Option<serde_json::Value> {
        let value = serde_json::to_value(self).ok()?;
        document::walk_json(&value, path).cloned()
    }

    /// Effective value rendered for a terminal: strings print bare, everything else as
    /// JSON (`null` for an unset optional key).
    pub fn get_rendered(&self, path: &str) -> Option<String> {
        self.get(path).map(|value| match value {
            serde_json::Value::String(text) => text,
            other => other.to_string(),
        })
    }

    /// Cross-field checks that serde cannot express.
    pub fn validate(&self) -> Result<(), SettingsError> {
        if let Some(digest) = &self.alerts.digest {
            expect(duration_is_valid(digest), "alerts.digest", digest, "4h")?;
        }

        if let Some(window) = &self.alerts.quiet_hours {
            expect(
                window_is_valid(window),
                "alerts.quiet_hours",
                window,
                "23:00-07:00",
            )?;
        }

        for (index, sink) in self.alerts.sinks.iter().enumerate() {
            let path = format!("alerts.sinks.{index}");
            match sink {
                Sink::File { path: file, .. } => {
                    expect(!file.trim().is_empty(), &path, file, "a file path")?
                }
                Sink::Telegram { token, chat_id, .. } => {
                    expect(!token.trim().is_empty(), &path, token, "token:…")?;
                    expect(!chat_id.trim().is_empty(), &path, chat_id, "a chat id")?;
                }
                Sink::Slack { webhook, .. } => {
                    expect(!webhook.trim().is_empty(), &path, webhook, "webhook:…")?
                }
                Sink::Webhook { url, .. } => {
                    expect(!url.trim().is_empty(), &path, url, "an https URL")?
                }
                Sink::Exec { command, .. } => {
                    expect(!command.is_empty(), &path, "command", "a non-empty argv")?
                }
            }
        }

        let mut seen = std::collections::BTreeSet::new();
        for token in &self.canary.tokens {
            expect(
                !token.id.trim().is_empty(),
                "canary.tokens",
                &token.id,
                "a non-empty id",
            )?;
            expect(
                seen.insert(token.id.as_str()),
                "canary.tokens",
                &token.id,
                "a unique id",
            )?;
        }

        Ok(())
    }
}

fn expect(ok: bool, path: &str, found: &str, wanted: &str) -> Result<(), SettingsError> {
    if ok {
        Ok(())
    } else {
        Err(SettingsError::Invalid {
            path: path.to_string(),
            message: format!("expected {wanted}, found {found:?}"),
        })
    }
}

/// `<n>(s|m|h|d)`, the form `docs/alerting.md` §10 uses (`4h`, `1h`, `30d`).
/// The grammar lives with the delivery window it feeds, so validation and
/// batching cannot drift apart.
fn duration_is_valid(text: &str) -> bool {
    alert::duration_millis(text).is_some()
}

/// `HH:MM-HH:MM`, the form §10 shows for `quiet_hours`. Parsed by the delivery
/// layer, so validation and quiet-hours suppression agree by construction.
fn window_is_valid(text: &str) -> bool {
    alert::QuietHours::parse(text).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct App {
    /// Start at login.
    pub autostart: bool,
    pub locale: Locale,
    pub theme: Theme,
    /// Tray resident; `false` means launch on demand.
    pub tray: bool,
    /// Where the config file lives, for the app's *open in editor* action. `None` means
    /// the default XDG path.
    pub config_path: Option<String>,
    pub log_level: LogLevel,
}

impl Default for App {
    fn default() -> Self {
        Self {
            autostart: false,
            locale: Locale::En,
            theme: Theme::System,
            tray: true,
            config_path: None,
            log_level: LogLevel::Info,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    #[default]
    En,
    Id,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Error,
    Warn,
    #[default]
    Info,
    Debug,
    Trace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Scope {
    pub home: bool,
    /// Project roots to watch.
    pub projects: Vec<String>,
    /// Extra paths outside the project roots.
    pub extra: Vec<String>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            home: true,
            projects: Vec::new(),
            extra: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Detect {
    pub preset: Preset,
    pub shadow_agents: ShadowAgents,
}

impl Default for Detect {
    fn default() -> Self {
        Self {
            preset: Preset::Balanced,
            shadow_agents: ShadowAgents::Flag,
        }
    }
}

/// Quiet drops D3/D4 from the digest; D1/D2 still page.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Preset {
    Quiet,
    #[default]
    Balanced,
    Strict,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ShadowAgents {
    #[default]
    Flag,
    Ignore,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Inventory {
    /// Agent families to treat as expected. Empty means no allowlist.
    pub allow: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Sensors {
    /// eBPF/ES profile. Off by default: unprivileged is the default posture.
    pub high_fidelity: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Canary {
    pub tokens: Vec<CanaryToken>,
}

/// A planted marker. The marker value itself is minted and kept `0600` by the canary
/// sensor, not written into the config file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CanaryToken {
    pub id: String,
    pub label: String,
    /// What can see this marker; drives the "what can see it" column in the app.
    pub channel: CanaryChannel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CanaryChannel {
    File,
    Dns,
    Sni,
    Payload,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Alerts {
    pub sinks: Vec<Sink>,
    pub default_privacy: Privacy,
    /// Digest window (`4h`); `None` means send immediately.
    pub digest: Option<String>,
    /// `23:00-07:00`. Criticals always pass.
    pub quiet_hours: Option<String>,
    /// Dead-man switch; `env:`/`keychain:` reference or an https URL.
    pub heartbeat_url: Option<String>,
    /// `--no-egress`: only `file` and `stdout` sinks remain.
    pub no_egress: bool,
}

impl Alerts {
    /// Digest window in milliseconds for the alert delivery manager.
    /// `None` means low/medium send immediately instead of batching.
    pub fn digest_window_mono(&self) -> Option<u64> {
        self.digest.as_deref().and_then(alert::duration_millis)
    }

    /// Quiet-hours window for the alert delivery manager.
    /// `None` means alerts page around the clock.
    pub fn quiet_hours_window(&self) -> Option<alert::QuietHours> {
        self.quiet_hours
            .as_deref()
            .and_then(alert::QuietHours::parse)
    }

    /// Delivery configuration built from `digest` and `quiet_hours`.
    pub fn delivery_config(&self) -> alert::DeliveryConfig {
        alert::DeliveryConfig {
            digest_window_mono: self.digest_window_mono(),
            quiet_hours: self.quiet_hours_window(),
            ..alert::DeliveryConfig::defaults()
        }
    }

    /// A delivery manager wired to these alert settings.
    pub fn delivery_manager(&self, spool: alert::BoundedSpool) -> alert::DeliveryManager {
        alert::DeliveryManager::new(spool, self.delivery_config())
    }
}

impl Default for Alerts {
    fn default() -> Self {
        Self {
            sinks: Vec::new(),
            default_privacy: Privacy::Minimal,
            digest: Some("4h".to_string()),
            quiet_hours: None,
            heartbeat_url: None,
            no_egress: false,
        }
    }
}

/// What a remote channel is allowed to see (`docs/alerting.md` §6).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Privacy {
    #[default]
    Minimal,
    Standard,
    Verbose,
}

#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

/// One channel, shaped exactly like `docs/alerting.md` §10: tagged by `type`, with only
/// that type's keys. Secret fields hold a `keychain:`/`env:` reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Sink {
    File {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        privacy: Option<Privacy>,
    },
    Telegram {
        token: String,
        chat_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_severity: Option<Severity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        privacy: Option<Privacy>,
    },
    Slack {
        webhook: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_severity: Option<Severity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        privacy: Option<Privacy>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        digest: Option<String>,
    },
    Webhook {
        url: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secret: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<WebhookFormat>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_severity: Option<Severity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        privacy: Option<Privacy>,
    },
    Exec {
        command: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_severity: Option<Severity>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum WebhookFormat {
    #[default]
    Json,
    Slack,
    Discord,
    Teams,
    Pagerduty,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Storage {
    /// Class name to retention window (`agent.transcript = "30d"`). The default table
    /// and the 512 MB FIFO cap belong to the store (T-004).
    pub retention: BTreeMap<String, String>,
    pub export_dir: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Rules {
    pub channel: RulesChannel,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            channel: RulesChannel::Stable,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RulesChannel {
    #[default]
    Stable,
    Beta,
    Pinned,
}

#[derive(Debug)]
pub enum SettingsError {
    Io(std::io::Error),
    Parse(toml::de::Error),
    Serialize(toml::ser::Error),
    Schema(serde_json::Error),
    /// A key or value the schema does not accept.
    Invalid {
        path: String,
        message: String,
    },
    /// No `HOME`/`XDG_CONFIG_HOME`, so there is no default config path.
    NoConfigDir,
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(formatter, "config file: {error}"),
            Self::Parse(error) => write!(formatter, "invalid TOML: {error}"),
            Self::Serialize(error) => write!(formatter, "could not render settings: {error}"),
            Self::Schema(error) => write!(formatter, "could not render schema: {error}"),
            Self::Invalid { path, message } => write!(formatter, "{path}: {message}"),
            Self::NoConfigDir => formatter.write_str("neither XDG_CONFIG_HOME nor HOME is set"),
        }
    }
}

impl std::error::Error for SettingsError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Parse(error) => Some(error),
            Self::Serialize(error) => Some(error),
            Self::Schema(error) => Some(error),
            Self::Invalid { .. } | Self::NoConfigDir => None,
        }
    }
}

impl From<std::io::Error> for SettingsError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

#[cfg(test)]
mod tests;
