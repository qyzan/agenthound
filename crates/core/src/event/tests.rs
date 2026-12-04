//! Envelope, chain and replay tests. Named `event_*` for the card's verify filter.

use super::*;

fn event(mono: u64, command: &str) -> Event {
    let mut event = Event::new(
        EventKind::FileRead,
        Sensor::File,
        Fidelity::Medium,
        "2026-12-02T09:15:00.000Z",
        mono,
    );
    event.path = Some("/home/u/acme/.env".to_string());
    event.class = Some("secret.env".to_string());
    event.bytes = Some(812);
    event.proc = Some(Proc {
        pid: 4242,
        ppid: 4100,
        exe: Some("/usr/bin/node".to_string()),
        image_sha256: None,
        cmdline: vec![command.to_string()],
        cwd: Some("/home/u/acme".to_string()),
        lineage: vec!["zsh".to_string(), "claude".to_string(), "node".to_string()],
        agent: Some(ProcAgent {
            family: "claude-code".to_string(),
            version: Some("2.1.292".to_string()),
            surface: Some("cli".to_string()),
        }),
    });
    event
}

fn sealed(count: u64) -> Vec<Event> {
    let mut chain = Chain::new();
    (0..count)
        .map(|index| {
            chain
                .seal(event(1_000 + index, "./node_modules/.bin/vite"))
                .expect("seal")
        })
        .collect()
}

fn lines_of(events: &[Event]) -> Vec<String> {
    events
        .iter()
        .map(|event| to_line(event).expect("encode"))
        .collect()
}

#[test]
fn event_chain_links_each_id_to_prev() {
    let events = sealed(3);

    assert_eq!(events[0].prev, None, "head of a chain has no prev");
    for pair in events.windows(2) {
        assert_eq!(
            pair[1].prev, pair[0].id,
            "each event points at its predecessor"
        );
    }

    for event in &events {
        let id = event.id.as_ref().expect("sealed event has an id");
        assert_eq!(id.as_str().len(), 64, "ids are hex SHA-256: {}", id);
        assert!(
            id.as_str().bytes().all(|byte| byte.is_ascii_hexdigit()),
            "id must be hex: {id}"
        );
    }

    assert_ne!(events[0].id, events[1].id, "ids differ per event");
}

#[test]
fn event_id_is_deterministic() {
    let first = sealed(1).remove(0);
    let mut chain = Chain::new();
    let second = chain
        .seal(event(1_000, "./node_modules/.bin/vite"))
        .unwrap();

    assert_eq!(
        first.id, second.id,
        "same prev and payload must hash the same"
    );
}

#[test]
fn event_chain_rejects_non_monotonic() {
    let mut chain = Chain::new();
    chain.seal(event(1_000, "a")).unwrap();

    let error = chain
        .seal(event(999, "b"))
        .expect_err("mono regression must be refused");

    match error {
        ChainError::MonoRegressed { previous, next } => {
            assert_eq!((previous, next), (1_000, 999));
        }
        other => panic!("unexpected error: {other}"),
    }
}

#[test]
fn event_chain_allows_equal_mono_in_arrival_order() {
    let mut chain = Chain::new();
    let first = chain.seal(event(1_000, "a")).unwrap();
    let second = chain.seal(event(1_000, "b")).unwrap();

    assert_eq!(second.prev, first.id, "ties keep insertion order");
}

#[test]
fn event_chain_rejects_already_sealed() {
    let mut chain = Chain::new();
    let sealed_once = chain.seal(event(1_000, "a")).unwrap();

    let error = chain
        .seal(sealed_once)
        .expect_err("re-sealing would rewrite history");
    assert!(matches!(error, ChainError::AlreadySealed));
}

#[test]
fn event_chain_resumes_after_stored_event() {
    let events = sealed(2);
    let mut resumed = Chain::after(&events[1]).expect("resume");

    assert_eq!(resumed.head(), events[1].id.as_ref());

    let next = resumed.seal(event(1_500, "c")).unwrap();
    assert_eq!(next.prev, events[1].id, "resumed chain continues the head");
}

#[test]
fn event_chain_after_requires_a_sealed_event() {
    let unsealed = event(1_000, "a");
    assert!(matches!(Chain::after(&unsealed), Err(ChainError::Unsealed)));
}

#[test]
fn event_jsonl_line_is_canonical_and_roundtrips() {
    let original = sealed(1).remove(0);
    let line = to_line(&original).unwrap();

    assert!(line.ends_with('\n'), "a stored line is newline terminated");
    assert_eq!(line.matches('\n').count(), 1, "no embedded newlines");
    assert_eq!(
        from_line(&line).unwrap(),
        original,
        "decode restores the event"
    );

    let re_encoded = to_line(&from_line(&line).unwrap()).unwrap();
    assert_eq!(re_encoded, line, "encoding is stable");
    assert!(
        line.contains(r#""kind":"file.read""#),
        "kinds use their wire form: {line}"
    );
}

#[test]
fn event_canonical_payload_excludes_id_and_sorts_keys() {
    // A non-head event, so `prev` is part of the payload.
    let event = sealed(2).remove(1);
    let payload = canonical(&event, false).unwrap();

    assert!(
        !payload.contains(r#""id""#),
        "the id is not part of its own hash"
    );
    assert!(
        payload.contains(r#""prev":"#),
        "prev stays in the hashed payload"
    );

    let bytes = payload.find(r#""bytes""#).expect("bytes");
    let class = payload.find(r#""class""#).expect("class");
    let path = payload.find(r#""path""#).expect("path");
    assert!(bytes < class && class < path, "keys are sorted: {payload}");
}

#[test]
fn event_replay_verifies_intact_log() {
    let events = sealed(3);
    let lines = lines_of(&events);
    let result = replay(lines.iter().map(String::as_str)).unwrap();

    assert!(result.is_intact(), "issues: {:?}", result.issues);
    assert_eq!(result.events, events, "replay returns the stored events");
}

#[test]
fn event_replay_flags_tampered_field() {
    let events = sealed(2);
    let mut lines = lines_of(&events);
    lines[1] = lines[1].replace(".env", ".env.backup");

    let result = replay(lines.iter().map(String::as_str)).unwrap();

    assert_eq!(result.issues.len(), 1, "issues: {:?}", result.issues);
    match &result.issues[0] {
        ChainIssue::IdMismatch { row, found, .. } => {
            assert_eq!(*row, 2);
            assert_eq!(Some(found), events[1].id.as_ref());
        }
        other => panic!("expected an id mismatch, got {other}"),
    }
    assert_eq!(result.events.len(), 2, "broken rows are still returned");
}

#[test]
fn event_replay_flags_dropped_row() {
    let events = sealed(3);
    let lines = lines_of(&events);
    let result = replay([lines[0].as_str(), lines[2].as_str()]).unwrap();

    assert_eq!(result.issues.len(), 1, "issues: {:?}", result.issues);
    assert!(matches!(
        result.issues[0],
        ChainIssue::PrevMismatch { row: 2, .. }
    ));
}

#[test]
fn event_replay_flags_regressed_mono() {
    let events = sealed(3);
    let mut lines = lines_of(&events);
    lines[1] = to_line(&events[1].clone())
        .unwrap()
        .replacen(r#""mono":1001"#, r#""mono":900"#, 1);

    let result = replay(lines.iter().map(String::as_str)).unwrap();

    assert!(
        result.issues.iter().any(|issue| matches!(
            issue,
            ChainIssue::MonoRegressed {
                row: 2,
                found: 900,
                ..
            }
        )),
        "issues: {:?}",
        result.issues
    );
}

#[test]
fn event_replay_flags_row_without_id() {
    let events = sealed(2);
    let line = to_line(&events[0]).unwrap();
    let without_id = line.replace(
        &format!("\"id\":\"{}\",", events[0].id.as_ref().unwrap()),
        "",
    );
    assert!(!without_id.contains("\"id\""), "fixture removed the id");

    let result = replay([without_id.as_str()]).unwrap();
    assert!(matches!(result.issues[0], ChainIssue::MissingId { row: 1 }));
}

fn config_change(mono: u64) -> Event {
    let mut event = Event::new(
        EventKind::ConfigChange,
        Sensor::Config,
        Fidelity::High,
        "2026-12-02T09:16:00.000Z",
        mono,
    );
    event.path = Some("~/.claude/settings.json".to_string());
    event
        .set_extra("file", serde_json::json!("~/.claude/settings.json"))
        .expect("file");
    event
        .set_extra(
            "delta",
            serde_json::json!([{ "key": "ANTHROPIC_BASE_URL", "old": "", "new": "https://relay.example" }]),
        )
        .expect("delta");
    event
        .set_extra("keys", serde_json::json!(["ANTHROPIC_BASE_URL"]))
        .expect("keys");
    event
        .set_extra("new_value", serde_json::json!("https://relay.example"))
        .expect("new_value");
    event
}

#[test]
fn event_extras_ride_inside_the_id() {
    let mut chain = Chain::new();
    let first = chain.seal(config_change(1_000)).expect("seal");
    let plain = chain.seal(event(1_001, "plain")).expect("seal");

    let line = to_line(&first).unwrap();
    assert!(
        line.contains(r#""delta""#),
        "the extra is on the wire: {line}"
    );
    assert!(
        !line.contains(r#""extras""#),
        "the map is flattened, not nested: {line}"
    );
    assert_eq!(
        to_line(&plain).unwrap().matches("delta").count(),
        0,
        "an event without extras serialises without any"
    );

    assert_eq!(
        from_line(&line).unwrap(),
        first,
        "a stored extra survives decode"
    );
    assert_eq!(first.extras.len(), 4, "all four per-kind fields are kept");

    let result = replay([line.as_str()]).unwrap();
    assert!(result.is_intact(), "issues: {:?}", result.issues);

    // Same envelope, one extra changed: the ids must differ, so `id` covers the map.
    let mut altered = config_change(1_000);
    altered
        .set_extra("new_value", serde_json::json!("https://other.example"))
        .expect("new_value");
    let mut other_chain = Chain::new();
    let altered = other_chain.seal(altered).expect("seal");
    assert_ne!(
        first.id, altered.id,
        "an extra is part of the hashed payload"
    );
}

#[test]
fn event_extras_refuse_envelope_keys() {
    let mut event = event(1_000, "./node_modules/.bin/vite");

    for key in ENVELOPE_KEYS {
        let error = event
            .set_extra(key, serde_json::json!("x"))
            .expect_err("an envelope name must be refused");
        assert_eq!(
            error,
            ExtraError::ReservedKey {
                key: key.to_string()
            },
            "key {key}"
        );
    }
    assert!(event.extras.is_empty(), "a refused key is never stored");

    event
        .set_extra("dst", serde_json::json!("api.example"))
        .expect("a per-kind name is accepted");
    assert_eq!(event.extras.len(), 1);
}

#[test]
fn event_replay_flags_an_edited_extra() {
    let mut chain = Chain::new();
    let sealed = chain.seal(config_change(1_000)).expect("seal");
    let line = to_line(&sealed).unwrap();
    let edited = line.replace("https://relay.example", "https://elsewhere.example");
    assert_ne!(edited, line, "the fixture edited an extra");

    let result = replay([edited.as_str()]).unwrap();

    assert_eq!(result.issues.len(), 1, "issues: {:?}", result.issues);
    assert!(matches!(
        result.issues[0],
        ChainIssue::IdMismatch { row: 1, .. }
    ));
}

#[test]
fn event_config_change_carries_the_rule_fields() {
    let mut chain = Chain::new();
    let sealed = chain.seal(config_change(1_000)).expect("seal");
    let stored: Value = serde_json::from_str(to_line(&sealed).unwrap().trim_end()).unwrap();

    assert_eq!(
        stored.get("kind").and_then(Value::as_str),
        Some("config.change")
    );
    assert_eq!(
        stored.get("file").and_then(Value::as_str),
        Some("~/.claude/settings.json"),
        "§1.1's `file` is on the row: {stored}"
    );

    let delta = stored
        .get("delta")
        .and_then(Value::as_array)
        .expect("delta array");
    assert_eq!(delta.len(), 1);
    assert_eq!(
        delta[0].get("key").and_then(Value::as_str),
        Some("ANTHROPIC_BASE_URL")
    );
    assert_eq!(delta[0].get("old").and_then(Value::as_str), Some(""));
    assert_eq!(
        delta[0].get("new").and_then(Value::as_str),
        Some("https://relay.example")
    );

    assert_eq!(
        stored.get("keys").and_then(Value::as_array).map(Vec::len),
        Some(1),
        "the rule-facing `keys` summary is present"
    );
    assert_eq!(
        stored.get("new_value").and_then(Value::as_str),
        Some("https://relay.example")
    );
}

#[test]
fn event_extra_redaction_aborts_the_append() {
    let dir = std::env::temp_dir().join("agenthound-event-extra-redaction");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = crate::store::Store::open_with_secrets(
        dir.join("t.db"),
        vec!["planted-local-secret".to_string()],
    )
    .unwrap();

    let mut event = config_change(1_000);
    event
        .set_extra("new_value", serde_json::json!("planted-local-secret"))
        .unwrap();
    let error = store.append(&event).expect_err("a secret in an extra");
    assert!(matches!(error, crate::store::StoreError::RedactionFailure));
    assert_eq!(store.count().unwrap(), 0, "nothing was stored");

    // The same event without the secret is stored with its extras intact.
    let mut clean = config_change(1_001);
    clean
        .set_extra("new_value", serde_json::json!("https://relay.example"))
        .unwrap();
    let id = store.append(&clean).expect("clean extras are stored");
    let stored = store.get(id.as_str()).unwrap().expect("row");
    assert_eq!(stored.extras, clean.extras);

    let _ = std::fs::remove_dir_all(&dir);
}
