//! T-232: a rule bundle is one Ed25519-signed envelope (`docs/adr/0011-rule-bundles.md`), and a
//! refused one never replaces what already works. The signing key is generated inside the test —
//! no private key exists in this repository.

use base64::Engine as _;
use detect::bundle::{
    BUNDLE_SCHEMA, Bundle, Channel, Keys, Refusal, fetch_allowed, install, load_verified,
    stored_version, verify,
};
use detect::run::{RuleContext, detectors_with_bundle, run_with_bundle};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use sha2::{Digest, Sha256};

const SHIPPED_REL_001: &str = include_str!("../../../rules/detection/AI-REL-001.toml");

/// A throwaway key for one test, and the table a build would carry as `key_id → public key`.
fn test_key() -> (Ed25519KeyPair, Keys) {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).expect("a throwaway signing key");
    let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).expect("the key pair");
    let mut public = [0u8; 32];
    public.copy_from_slice(pair.public_key().as_ref());
    (pair, Keys::new([("ah-test-1".to_string(), public)]))
}

/// One envelope around a body, signed exactly as the pipeline signs it.
fn envelope(pair: &Ed25519KeyPair, body: &str) -> String {
    let signature = pair.sign(body.as_bytes());
    serde_json::json!({
        "schema": BUNDLE_SCHEMA,
        "body": body,
        "signature": base64::engine::general_purpose::STANDARD.encode(signature.as_ref()),
        "key_id": "ah-test-1",
    })
    .to_string()
}

/// A body carrying one rule, with its own digest.
fn body_for(version: u64, id: &str, toml: &str) -> String {
    serde_json::json!({
        "channel": "stable",
        "version": version,
        "issued_at": "2026-12-06T00:00:00Z",
        "rules": [{
            "id": id,
            "path": format!("detection/{id}.toml"),
            "sha256": hex(&Sha256::digest(toml.as_bytes())),
            "toml": toml,
        }],
    })
    .to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The shipped REL-001 data with only its sandbox branch's title changed: proof that the data a
/// bundle carries is what a detector runs with.
fn retitled_rel_001() -> String {
    SHIPPED_REL_001.replace(
        "title_sandbox = \"Agent sandbox switched off\"",
        "title_sandbox = \"Agent sandbox switched off (channel)\"",
    )
}

fn validate(bundle: &Bundle) -> Result<(), Refusal> {
    detectors_with_bundle(&RuleContext::default(), Some(bundle)).map(|_| ())
}

/// One `config.change` row in the shape the config sensor stores: the sandbox switched off.
fn sandbox_off() -> serde_yaml::Value {
    serde_yaml::from_str(
        "kind: config.change\nid: evt-sandbox\nfile: ~/.codex/config.toml\nkeys: [sandbox_mode]\nnew_value: \"danger-full-access\"\n",
    )
    .expect("a config.change event")
}

fn store() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ah-bundle-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|now| now.subsec_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Positive: a bundle signed by a key this build holds loads, is stored, and the rule it carries
/// is what the detector runs with — the shipped title is gone, the channel's is there.
#[test]
fn bundle_a_signed_bundle_loads_and_its_rule_data_runs() {
    let (pair, keys) = test_key();
    let dir = store();
    let raw = envelope(&pair, &body_for(2, "AI-REL-001", &retitled_rel_001()));

    let bundle = install(&dir, &raw, &keys, &validate).expect("a signed bundle installs");
    assert_eq!(bundle.version, 2);
    assert_eq!(
        stored_version(&dir),
        Some(2),
        "the version is what the store keeps"
    );
    let stored = load_verified(&dir, &keys)
        .expect("the store re-verifies")
        .expect("a stored bundle");
    assert_eq!(stored.version, 2);

    let event = sandbox_off();
    let with_bundle = run_with_bundle(
        std::slice::from_ref(&event),
        &RuleContext::default(),
        Some(&stored),
    );
    let fired = with_bundle
        .iter()
        .find(|finding| finding.rule == "AI-REL-001")
        .expect("the sandbox branch fires");
    assert_eq!(
        fired.title, "Agent sandbox switched off (channel)",
        "the firing uses the bundle's title"
    );

    let shipped = run_with_bundle(std::slice::from_ref(&event), &RuleContext::default(), None);
    let fired = shipped
        .iter()
        .find(|finding| finding.rule == "AI-REL-001")
        .expect("the shipped rule fires too");
    assert_eq!(
        fired.title, "Agent sandbox switched off",
        "the same detector, the shipped data"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: a rule whose bytes no longer match its sha256 is refused, and the bundle that was
/// already there is still the one a run loads.
#[test]
fn bundle_a_tampered_rule_is_refused_and_the_previous_bundle_stays() {
    let (pair, keys) = test_key();
    let dir = store();
    let first = envelope(&pair, &body_for(1, "AI-REL-001", SHIPPED_REL_001));
    install(&dir, &first, &keys, &validate).expect("the first bundle installs");

    // The body is signed but the rule's own digest no longer describes its bytes.
    let mut tampered = body_for(2, "AI-REL-001", SHIPPED_REL_001);
    tampered = tampered.replace(
        "AI CLI endpoint redirected away from the vendor",
        "AI CLI endpoint redirected away from the vendor ",
    );
    let second = envelope(&pair, &tampered);
    let refused = install(&dir, &second, &keys, &validate).expect_err("a tampered rule is refused");
    assert_eq!(refused, Refusal::RuleDigest("AI-REL-001".to_string()));

    assert_eq!(
        stored_version(&dir),
        Some(1),
        "the previous bundle is untouched"
    );
    let active = load_verified(&dir, &keys)
        .expect("the store still verifies")
        .expect("the previous bundle");
    assert_eq!(active.version, 1, "the last good bundle stays active");
    assert_eq!(
        active.rule_data("AI-REL-001"),
        Some(SHIPPED_REL_001),
        "with its own rule data, not the refused one"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: an envelope whose body changed after signing is refused — the signature covers the
/// exact bytes, so a rewritten rule cannot ride on an old signature.
#[test]
fn bundle_a_body_changed_after_signing_is_refused() {
    let (pair, keys) = test_key();
    let body = body_for(1, "AI-REL-001", SHIPPED_REL_001);
    let signed = envelope(&pair, &body);
    let edited = signed.replace("danger-full-access", "danger-full-access ");
    assert_ne!(signed, edited, "the test really changed the body");
    let mut value: serde_json::Value = serde_json::from_str(&signed).expect("the envelope");
    let inner = value["body"].as_str().expect("body").replace(
        "AI CLI endpoint redirected away from the vendor",
        "AI CLI endpoint redirected away from the vendor?",
    );
    value["body"] = serde_json::Value::String(inner);
    assert_eq!(
        verify(&value.to_string(), &keys).expect_err("a changed body is refused"),
        Refusal::Signature
    );
}

/// Negative: a bundle signed by a key this build does not have is refused, never "loaded anyway".
#[test]
fn bundle_an_unknown_key_is_refused() {
    let (pair, _keys) = test_key();
    let raw = envelope(&pair, &body_for(1, "AI-REL-001", SHIPPED_REL_001));
    let other = Keys::new([("ah-other-9".to_string(), [7u8; 32])]);
    assert_eq!(
        verify(&raw, &other).expect_err("an unknown key is refused"),
        Refusal::UnknownKey("ah-test-1".to_string())
    );
}

/// Negative: a replay of an older publication does not replace the newer bundle.
#[test]
fn bundle_an_older_version_does_not_replace_a_newer_one() {
    let (pair, keys) = test_key();
    let dir = store();
    install(
        &dir,
        &envelope(&pair, &body_for(7, "AI-REL-001", SHIPPED_REL_001)),
        &keys,
        &validate,
    )
    .expect("version 7 installs");
    let replay = install(
        &dir,
        &envelope(&pair, &body_for(6, "AI-REL-001", SHIPPED_REL_001)),
        &keys,
        &validate,
    )
    .expect_err("an older version is refused");
    assert_eq!(
        replay,
        Refusal::Version {
            stored: 7,
            offered: 6
        }
    );
    assert_eq!(stored_version(&dir), Some(7));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: a rule the bundle carries that does not parse refuses the whole bundle, so a run
/// never loses a detector to a bad publication.
#[test]
fn bundle_a_rule_that_does_not_load_refuses_the_bundle() {
    let (pair, keys) = test_key();
    let dir = store();
    let broken = format!("{SHIPPED_REL_001}\nnot_a_key = 1\n");
    let raw = envelope(&pair, &body_for(1, "AI-REL-001", &broken));
    match install(&dir, &raw, &keys, &validate) {
        Err(Refusal::RuleData { id, .. }) => assert_eq!(id, "AI-REL-001"),
        other => panic!("a rule with an unknown key must be refused: {other:?}"),
    }
    assert_eq!(stored_version(&dir), None, "nothing was written");
    let _ = std::fs::remove_dir_all(&dir);
}

/// ADR-0011 §6: `pinned` never fetches, the cord stops the fetch, and a build with no key does
/// not ask for what it could not verify.
#[test]
fn bundle_pinned_never_fetches() {
    assert!(
        !fetch_allowed(Channel::Pinned, false, true),
        "pinned never fetches"
    );
    assert!(
        !fetch_allowed(Channel::Stable, true, true),
        "the cord stops the fetch"
    );
    assert!(
        !fetch_allowed(Channel::Stable, false, false),
        "no key, no fetch"
    );
    assert!(
        fetch_allowed(Channel::Stable, false, true),
        "stable fetches"
    );
    assert!(fetch_allowed(Channel::Beta, false, true), "beta fetches");
    assert_eq!(Channel::from_word("beta"), Some(Channel::Beta));
    assert_eq!(Channel::from_word("channels"), None);
}
