//! Tests for the cheap gate (ARCHITECTURE §6.6).
//! Verify with: cargo test -p detect gate_

use detect::gate::*;
use serde_json::json;

/// Bloom filter: insert and find.
#[test]
fn gate_bloom_filter_insert_and_find() {
    let mut bloom = BloomFilter::new(100, 0.01);
    bloom.insert(b"example.com");
    bloom.insert(b"api.test.com");

    assert!(bloom.might_contain(b"example.com"));
    assert!(bloom.might_contain(b"api.test.com"));
    // A value never inserted might still be a false positive, but with
    // a low fp rate it should be very unlikely for a short string.
    // We only assert no false negatives.
}

/// Bloom filter: no false negatives.
#[test]
fn gate_bloom_no_false_negatives() {
    let mut bloom = BloomFilter::new(1000, 0.01);
    let values: Vec<String> = (0..100)
        .map(|i| format!("host-{}.example.com", i))
        .collect();
    for v in &values {
        bloom.insert(v.as_bytes());
    }
    for v in &values {
        assert!(
            bloom.might_contain(v.as_bytes()),
            "false negative for {}",
            v
        );
    }
}

/// Bloom filter: miss means definitely not present.
#[test]
fn gate_bloom_miss_means_not_present() {
    let mut bloom = BloomFilter::new(100, 0.01);
    bloom.insert(b"example.com");
    // A bloom miss means definitely not present. We can't easily test
    // a guaranteed miss, but we can test that the filter has the right
    // structure. This test mainly ensures the API works.
    // (False positives are allowed, so we don't assert on random strings.)
    assert!(bloom.might_contain(b"example.com"));
}

/// Path class set: contains and insert.
#[test]
fn gate_path_class_set() {
    let mut set = PathClassSet::new(&["secret.env", "secret.key", "secret.token"]);
    assert!(set.contains("secret.env"));
    assert!(set.contains("secret.key"));
    assert!(!set.contains("other"));
    assert!(!set.contains("agent.transcript"));

    set.insert("secret.new");
    assert!(set.contains("secret.new"));
}

/// Destination allowlist: bloom + exact set.
#[test]
fn gate_destination_allowlist() {
    let mut allowlist = DestinationAllowlist::new(100, 0.01);
    allowlist.insert("api.anthropic.com");
    allowlist.insert("api.openai.com");

    // Allowlisted destinations return true
    assert!(allowlist.is_allowlisted("api.anthropic.com"));
    assert!(allowlist.is_allowlisted("api.openai.com"));

    // Non-allowlisted destinations: bloom might say "maybe" but exact check says no
    // (with small probability of false positive from bloom)
    assert!(!allowlist.is_allowlisted("evil.example.com"));
}

/// Lineage cache: register, lookup, invalidate.
#[test]
fn gate_lineage_cache() {
    let mut cache = LineageCache::new();
    cache.register(100, "session-1");
    cache.register(200, "session-2");

    assert_eq!(cache.lookup(100), Some("session-1"));
    assert_eq!(cache.lookup(200), Some("session-2"));
    assert_eq!(cache.lookup(999), None);

    // Invalidate on exec/exit
    cache.invalidate(100);
    assert_eq!(cache.lookup(100), None);
    assert_eq!(cache.lookup(200), Some("session-2"));
}

/// Cheap gate: secret-class path passes.
#[test]
fn gate_passes_secret_class_path() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    let event = json!({
        "kind": "file.read",
        "class": "secret.env",
        "proc": { "pid": 100 },
    });
    assert!(gate.passes(&event));
}

/// Cheap gate: non-secret-class path is filtered.
#[test]
fn gate_filters_non_secret_class() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    let event = json!({
        "kind": "file.read",
        "class": "agent.transcript",
        "proc": { "pid": 100 },
    });
    assert!(!gate.passes(&event));
}

/// Cheap gate: allowlisted destination is filtered.
#[test]
fn gate_filters_allowlisted_destination() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    let event = json!({
        "kind": "net.egress",
        "class": "secret.env",
        "dst": { "sni": "api.anthropic.com" },
        "proc": { "pid": 100 },
    });
    assert!(!gate.passes(&event));
}

/// Cheap gate: non-allowlisted destination passes.
#[test]
fn gate_passes_non_allowlisted_destination() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    let event = json!({
        "kind": "net.egress",
        "class": "secret.env",
        "dst": { "sni": "evil.example.com" },
        "proc": { "pid": 100 },
    });
    assert!(gate.passes(&event));
}

/// Cheap gate: an unknown process passes — an unrecognised pid is what detection is for.
#[test]
fn gate_passes_unknown_process() {
    let gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    // Don't register any session

    let event = json!({
        "kind": "file.read",
        "class": "secret.env",
        "proc": { "pid": 999 },
    });
    assert!(
        gate.passes(&event),
        "an unknown pid must reach the detector"
    );
    assert_eq!(
        gate.session_for(999),
        None,
        "the cache still has no session"
    );
}

/// `CheapGate::default()` filters nothing: no class set, no allowlist, and an unknown pid is
/// still an event the detector should see.
#[test]
fn gate_default_does_not_filter() {
    assert!(
        !PathClassSet::default().is_active(),
        "the default class set is not a filter"
    );

    let gate = CheapGate::default();
    let events = [
        json!({
            "kind": "file.read",
            "class": "agent.transcript",
            "proc": { "pid": 999 },
        }),
        json!({
            "kind": "net.egress",
            "class": "secret.env",
            "dst": { "sni": "api.anthropic.com" },
            "proc": { "pid": 1000 },
        }),
    ];
    for event in &events {
        assert!(
            gate.passes(event),
            "a default gate must not filter: {event}"
        );
    }
}

/// Cheap gate: event without class passes through (not a path event).
#[test]
fn gate_passes_event_without_class() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    let event = json!({
        "kind": "proc.exec",
        "proc": { "pid": 100 },
    });
    assert!(gate.passes(&event));
}

/// Cheap gate: event without pid passes through (not a proc event).
#[test]
fn gate_passes_event_without_pid() {
    let gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    // No session registered, but no pid in event either

    let event = json!({
        "kind": "config.change",
        "class": "secret.env",
    });
    assert!(gate.passes(&event));
}

/// Cheap gate: invalidate session removes pid.
#[test]
fn gate_invalidate_session() {
    let mut gate = CheapGate::new(&["secret.env", "secret.key"], &["api.anthropic.com"], 0.01);
    gate.register_session(100, "session-1");

    // Before invalidation: the session is known and the event passes
    let event = json!({
        "kind": "file.read",
        "class": "secret.env",
        "proc": { "pid": 100 },
    });
    assert!(gate.passes(&event));
    assert_eq!(gate.session_for(100), Some("session-1"));

    // Invalidate (simulating exec/exit)
    gate.invalidate(100);

    // After invalidation the pid is unknown, which is not a reason to hide the event
    assert_eq!(gate.session_for(100), None);
    assert!(
        gate.passes(&event),
        "losing a session must not drop the event"
    );
}

/// Cheap gate: runtime insertion of path class and destination.
#[test]
fn gate_runtime_insertion() {
    let mut gate = CheapGate::new(&[], &[], 0.01);
    gate.register_session(100, "session-1");

    // Initially, no secret classes → filtered
    let event = json!({
        "kind": "file.read",
        "class": "secret.new",
        "proc": { "pid": 100 },
    });
    assert!(!gate.passes(&event));

    // Insert the path class
    gate.path_class_insert("secret.new");
    assert!(gate.passes(&event));
}
