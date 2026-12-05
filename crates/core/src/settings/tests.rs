//! Settings schema tests. Named `settings_*` for the card's verify filter.

use super::*;

#[test]
fn settings_defaults_follow_the_documented_posture() {
    let settings = Settings::defaults();

    assert!(
        !settings.sensors.high_fidelity,
        "unprivileged is the default"
    );
    assert_eq!(
        settings.app.theme,
        Theme::Dark,
        "dark is the default theme (§3, decided 2026-12-05)"
    );
    assert_eq!(settings.detect.preset, Preset::Balanced);
    assert_eq!(settings.detect.shadow_agents, ShadowAgents::Flag);
    assert_eq!(settings.alerts.default_privacy, Privacy::Minimal);
    assert_eq!(settings.alerts.digest.as_deref(), Some("4h"));
    assert!(!settings.alerts.no_egress);
    assert_eq!(settings.rules.channel, RulesChannel::Stable);
    assert!(settings.alerts.sinks.is_empty());
}

#[test]
fn settings_roundtrip_through_toml() {
    let mut settings = Settings::defaults();
    settings.app.locale = Locale::Id;
    settings.scope.projects = vec!["/home/u/acme".to_string()];
    settings.alerts.sinks.push(Sink::File {
        path: "~/.local/share/agenthound/alerts.jsonl".to_string(),
        privacy: Some(Privacy::Verbose),
    });

    let text = settings.to_toml_string().unwrap();
    let parsed = Settings::from_toml_str(&text).unwrap();

    assert_eq!(parsed, settings);
}

#[test]
fn settings_partial_file_keeps_defaults() {
    let settings = Settings::from_toml_str("[detect]\npreset = \"strict\"\n").unwrap();

    assert_eq!(settings.detect.preset, Preset::Strict);
    assert_eq!(settings.detect.shadow_agents, ShadowAgents::Flag);
    assert!(settings.app.tray, "untouched keys keep their default");
    assert_eq!(settings.alerts.default_privacy, Privacy::Minimal);
}

#[test]
fn settings_unknown_key_is_rejected() {
    let error = Settings::from_toml_str("[app]\nautostart = true\nnope = 1\n")
        .expect_err("a typo must not be silently ignored");

    assert!(matches!(error, SettingsError::Parse(_)), "got {error}");
}

#[test]
fn settings_invalid_enum_is_rejected() {
    let error =
        Settings::from_toml_str("[detect]\npreset = \"paranoid\"\n").expect_err("not a preset");

    assert!(matches!(error, SettingsError::Parse(_)), "got {error}");
}

#[test]
fn settings_rejects_bad_digest_and_window() {
    let digest = Settings::from_toml_str("[alerts]\ndigest = \"4 hours\"\n")
        .expect_err("unit must be one of s/m/h/d");
    assert!(
        matches!(&digest, SettingsError::Invalid { path, .. } if path == "alerts.digest"),
        "got {digest}"
    );

    let window = Settings::from_toml_str("[alerts]\nquiet_hours = \"25:00-07:00\"\n")
        .expect_err("hour 25 is not a clock");
    assert!(
        matches!(&window, SettingsError::Invalid { path, .. } if path == "alerts.quiet_hours"),
        "got {window}"
    );

    assert!(Settings::from_toml_str("[alerts]\nquiet_hours = \"23:00-07:00\"\n").is_ok());
}

#[test]
fn settings_rejects_duplicate_canary_ids() {
    let text = r#"
[[canary.tokens]]
id = "can-1"
label = "prod .env"
channel = "dns"

[[canary.tokens]]
id = "can-1"
label = "duplicate"
channel = "file"
"#;

    let error = Settings::from_toml_str(text).expect_err("ids address tokens; they must be unique");
    assert!(
        matches!(&error, SettingsError::Invalid { path, .. } if path == "canary.tokens"),
        "got {error}"
    );
}

#[test]
fn settings_sink_shapes_match_the_alerting_sample() {
    // Verbatim shape from docs/alerting.md §10.
    let text = r#"
[alerts]
default_privacy = "minimal"
digest = "4h"
quiet_hours = "23:00-07:00"
heartbeat_url = "env:AGENTHOUND_HEARTBEAT"

[[alerts.sinks]]
type = "file"
path = "~/.local/share/agenthound/alerts.jsonl"
privacy = "verbose"

[[alerts.sinks]]
type = "telegram"
token = "keychain:agenthound-telegram"
chat_id = "123456789"
min_severity = "high"

[[alerts.sinks]]
type = "slack"
webhook = "env:AGENTHOUND_SLACK_WEBHOOK"
min_severity = "high"
privacy = "minimal"
digest = "1h"

[[alerts.sinks]]
type = "webhook"
url = "https://sec.internal.example/hooks/agenthound"
secret = "keychain:agenthound-hook-hmac"
format = "json"
min_severity = "medium"
privacy = "standard"

[[alerts.sinks]]
type = "exec"
command = ["notify-send", "-u", "critical", "agenthound", "$AH_TITLE"]
min_severity = "critical"
"#;

    let settings = Settings::from_toml_str(text).unwrap();
    let sinks = &settings.alerts.sinks;

    assert_eq!(sinks.len(), 5);
    assert!(matches!(
        &sinks[0],
        Sink::File {
            privacy: Some(Privacy::Verbose),
            ..
        }
    ));
    assert!(matches!(
        &sinks[1],
        Sink::Telegram {
            min_severity: Some(Severity::High),
            ..
        }
    ));
    assert!(matches!(
        &sinks[2],
        Sink::Slack { digest: Some(digest), .. } if digest == "1h"
    ));
    assert!(matches!(
        &sinks[3],
        Sink::Webhook {
            format: Some(WebhookFormat::Json),
            ..
        }
    ));
    assert!(matches!(
        &sinks[4],
        Sink::Exec {
            min_severity: Some(Severity::Critical),
            ..
        }
    ));
}

#[test]
fn settings_sink_of_unknown_type_is_rejected() {
    let error = Settings::from_toml_str("[[alerts.sinks]]\ntype = \"carrier-pigeon\"\n")
        .expect_err("unknown type must fail at load");

    assert!(matches!(error, SettingsError::Parse(_)), "got {error}");
}

#[test]
fn settings_get_reads_dotted_paths() {
    let text = r#"
[[alerts.sinks]]
type = "file"
path = "/tmp/alerts.jsonl"
"#;
    let settings = Settings::from_toml_str(text).unwrap();

    assert_eq!(
        settings.get_rendered("alerts.default_privacy").as_deref(),
        Some("minimal")
    );
    assert_eq!(
        settings.get_rendered("alerts.sinks.0.type").as_deref(),
        Some("file")
    );
    assert_eq!(settings.get_rendered("alerts.sinks.7"), None);
    assert_eq!(settings.get_rendered("nope.nope"), None);
    assert_eq!(
        settings.get_rendered("alerts.quiet_hours").as_deref(),
        Some("null"),
        "an unset optional key exists but has no value"
    );
}

#[test]
fn settings_set_edits_only_that_key() {
    let mut document = Document::empty();
    document.set("detect.preset", "strict").unwrap();

    let text = document.to_toml_string();
    assert!(text.contains("strict"), "{text}");
    assert!(
        !text.contains("autostart"),
        "defaults are not materialised into the file: {text}"
    );
    assert_eq!(document.effective().unwrap().detect.preset, Preset::Strict);
}

#[test]
fn settings_set_rejects_unknown_key_and_keeps_the_document() {
    let mut document = Document::empty();
    document.set("detect.preset", "strict").unwrap();

    let error = document
        .set("detect.sensitivity", "high")
        .expect_err("unknown key");
    assert!(
        matches!(
            error,
            SettingsError::Parse(_) | SettingsError::Invalid { .. }
        ),
        "got {error}"
    );
    assert_eq!(document.get("detect.sensitivity"), None);
    assert_eq!(
        document.effective().unwrap().detect.preset,
        Preset::Strict,
        "a rejected edit changes nothing"
    );
}

#[test]
fn settings_set_parses_literals_and_bare_strings() {
    let mut document = Document::empty();

    document.set("scope.home", "false").unwrap();
    document.set("app.locale", "id").unwrap();
    document
        .set("scope.projects", r#"["/tmp/a", "/tmp/b"]"#)
        .unwrap();

    let settings = document.effective().unwrap();
    assert!(!settings.scope.home, "literals keep their type");
    assert_eq!(settings.app.locale, Locale::Id, "a bare word is a string");
    assert_eq!(settings.scope.projects, ["/tmp/a", "/tmp/b"]);
}

#[test]
fn settings_set_cannot_write_an_invalid_value() {
    let mut document = Document::empty();

    assert!(document.set("detect.preset", "paranoid").is_err());
    assert!(document.set("alerts.digest", "soon").is_err());
    assert!(document.set("app.locale", "fr").is_err());
    assert_eq!(
        document.effective().unwrap(),
        Settings::defaults(),
        "failed edits leave the document at its defaults"
    );
}

#[test]
fn settings_schema_exports_groups_and_enums() {
    let schema = Settings::json_schema();
    let properties = &schema["properties"];

    for group in [
        "app",
        "scope",
        "detect",
        "inventory",
        "sensors",
        "canary",
        "alerts",
        "storage",
        "rules",
    ] {
        assert!(
            properties.get(group).is_some(),
            "schema is missing the {group} group"
        );
    }

    // schemars hoists named types into `$defs` and references them from properties.
    let preset = &schema["$defs"]["Preset"]["enum"];
    let presets: Vec<&str> = preset
        .as_array()
        .expect("enum")
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    assert_eq!(presets, ["quiet", "balanced", "strict"]);

    assert_eq!(schema["title"], "Settings");
    assert!(
        Settings::json_schema_pretty()
            .unwrap()
            .contains("\"$schema\""),
        "the exported document is JSON Schema"
    );
}

#[test]
fn settings_document_saves_and_reloads() {
    let path = std::env::temp_dir().join(format!(
        "agenthound-settings-{}-{}.toml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.subsec_nanos())
            .unwrap_or_default()
    ));

    let mut document = Document::load(&path).unwrap();
    assert_eq!(document.effective().unwrap(), Settings::defaults());
    document.set("app.locale", "id").unwrap();
    document.save(&path).unwrap();

    let reloaded = Document::load(&path).unwrap();
    assert_eq!(reloaded.effective().unwrap().app.locale, Locale::Id);

    std::fs::remove_file(&path).ok();
}

#[test]
fn alerts_digest_window_mono_matches_digest() {
    let settings = Settings::defaults();
    assert_eq!(
        settings.alerts.digest_window_mono(),
        Some(4 * 60 * 60 * 1000),
        "the default \"4h\" must drive a 4-hour digest window"
    );

    let mut immediate = Settings::defaults();
    immediate.alerts.digest = None;
    assert_eq!(
        immediate.alerts.digest_window_mono(),
        None,
        "an unset digest must disable batching"
    );
}

#[test]
fn alerts_quiet_hours_window_matches_settings() {
    let mut settings = Settings::defaults();
    assert_eq!(
        settings.alerts.quiet_hours_window(),
        None,
        "quiet hours are off by default"
    );

    settings.alerts.quiet_hours = Some("23:00-07:00".to_string());
    let window = settings
        .alerts
        .quiet_hours_window()
        .expect("23:00-07:00 must parse");
    assert!(window.contains(2 * 60), "02:00 is inside the window");
    assert!(!window.contains(12 * 60), "12:00 is outside the window");
}

#[test]
fn alerts_from_settings_builds_delivery_config() {
    let mut settings = Settings::defaults();
    settings.alerts.quiet_hours = Some("23:00-07:00".to_string());
    let config = settings.alerts.delivery_config();
    assert_eq!(config.digest_window_mono, Some(4 * 60 * 60 * 1000));
    assert!(
        config.quiet_hours.is_some(),
        "quiet hours must reach the manager"
    );
}

#[test]
fn non_default_digest_reaches_the_delivery_manager() {
    let settings = Settings::from_toml_str("[alerts]\ndigest = \"1h\"\n")
        .expect("1h is a valid digest window");

    assert_eq!(
        settings.alerts.delivery_config().digest_window_mono,
        Some(60 * 60 * 1000),
        "the configured 1h must replace the 4h default"
    );

    let spool = alert::BoundedSpool::new(alert::SpoolConfig {
        max_total_bytes: 10_000,
        retry_ladder: vec![1_000],
        dead_man_interval_mono: None,
        dead_man_url: None,
        dead_man_secret: None,
    });
    assert_eq!(
        settings
            .alerts
            .delivery_manager(spool)
            .config
            .digest_window_mono,
        Some(60 * 60 * 1000),
        "DeliveryManager must run with the configured window"
    );
}
