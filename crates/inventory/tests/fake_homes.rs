//! T-014: one fake home per family, plus a negative home.
//!
//! Verify: `cargo test -p inventory --test fake_homes`
//!
//! Each fixture under `tests/fixtures/homes/<family>/` contains only that family's
//! artifacts (a binary in a scanned directory and, where the signature declares one, a
//! config directory). The fixtures are data, not code: adding a family means adding a
//! directory and one entry in `FAMILIES`.
//!
//! `antigravity` ships only its `agy` binary here: its real config profile is nested under
//! `~/.gemini/`, which would make the gemini-cli signature claim the same home.
//!
//! The negative home is an empty directory created at run time, because Git cannot store
//! an empty tree and any file in it would be a scan candidate. Note that `scan_home` also
//! walks fixed system directories (`/usr/bin`, …), so every assertion here is scoped to
//! the home path under test.
//!
//! T-104: a file that matches no family is a *candidate*, never an `Install`, and
//! `counts.installs` counts `(family, scope)` pairs (`docs/inventory.md` §6).

use std::path::{Path, PathBuf};

use inventory::{Install, Registry, scan_home};

/// Families seeded in `rules/agents/` (`docs/inventory.md` §2).
const FAMILIES: [&str; 17] = [
    "claude-code",
    "codex",
    "cursor",
    "aider",
    "gemini-cli",
    "ollama",
    "amp",
    "antigravity",
    "cline",
    "copilot-cli",
    "crush",
    "freebuff",
    "goose",
    "kiro",
    "opencode",
    "qwen",
    "windsurf",
];

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/homes")
}

fn fixture_home(family: &str) -> PathBuf {
    fixtures_root().join(family)
}

/// Installs whose path lies inside `home`, ignoring the system-directory scan.
fn installs_under<'a>(installs: &'a [Install], home: &Path) -> Vec<&'a Install> {
    installs
        .iter()
        .filter(|install| install.path.starts_with(home))
        .collect()
}

fn agent_families(installs: &[Install]) -> Vec<String> {
    let mut families: Vec<String> = installs
        .iter()
        .filter_map(|install| install.family.clone())
        .collect();
    families.sort();
    families.dedup();
    families
}

#[test]
fn every_family_has_a_fake_home_that_is_detected() {
    for family in FAMILIES {
        let home = fixture_home(family);
        assert!(
            home.is_dir(),
            "missing fixture home for {family} at {}",
            home.display()
        );

        let installs = scan_home(&home);
        let scoped = installs_under(&installs, &home);
        let detected: Vec<&Install> = scoped
            .iter()
            .copied()
            .filter(|install| install.family.as_deref() == Some(family))
            .collect();

        println!(
            "{family:<12} entries_under_home={} detected={} scopes={:?}",
            scoped.len(),
            detected.len(),
            detected.iter().map(|i| i.scope.clone()).collect::<Vec<_>>()
        );

        assert!(
            !detected.is_empty(),
            "{family}: fixture home produced no install for its own family"
        );
        assert!(
            detected.iter().any(|install| install.scope != "config"),
            "{family}: only a config remnant was found, no installer artifact"
        );

        // Every entry the home produced is claimed by a family: `/usr/bin` is full of
        // unmatched files, and none of them may leak into this home's installs.
        assert!(
            scoped.iter().all(|install| install.family.is_some()),
            "{family}: a family-less entry was reported as an install"
        );

        let registry =
            Registry::from_installs(&scoped.iter().map(|i| (*i).clone()).collect::<Vec<_>>());
        println!(
            "{family:<12} installs={} families={}",
            registry.counts.installs, registry.counts.families
        );
        assert_eq!(
            registry.counts.installs,
            detected.len(),
            "{family}: counts.installs should equal the family artifacts under the home"
        );
        assert_eq!(
            registry.counts.families, 1,
            "{family}: one family, one entry in the headline count"
        );
    }
}

/// The scanned-but-unclaimed list is diagnostics: available, and excluded from counts.
#[test]
fn unmatched_files_are_candidates_not_installs() {
    let home = std::env::temp_dir().join(format!("agenthound-candidates-{}", std::process::id()));
    std::fs::create_dir_all(home.join("bin")).unwrap();
    let decoy = home.join("bin/not-an-agent");
    std::fs::write(&decoy, b"#!/bin/sh\n").unwrap();
    let agent = home.join("bin/claude");
    std::fs::write(&agent, b"#!/bin/sh\n").unwrap();

    let installs = scan_home(&home);
    let candidates = inventory::scan_candidates(&home);

    let scoped_installs = installs_under(&installs, &home);
    assert!(
        scoped_installs.iter().all(|i| i.path != decoy),
        "an unmatched file became an install"
    );
    assert!(
        scoped_installs.iter().any(|i| i.path == agent),
        "the real agent binary was not scanned as an install"
    );
    assert!(
        candidates.iter().any(|c| c.path == decoy),
        "the unmatched file should still be reported as a candidate"
    );
    assert!(
        !candidates.iter().any(|c| c.path == agent),
        "a claimed binary must not also be a candidate"
    );

    let _ = std::fs::remove_dir_all(&home);
}

/// `installs` is `(family, scope)` pairs, so the same binary found twice on PATH is one
/// install, not two (`docs/inventory.md` §6).
#[test]
fn duplicate_paths_count_once_per_family_and_scope() {
    let home = std::env::temp_dir().join(format!("agenthound-pairs-{}", std::process::id()));
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::create_dir_all(home.join(".local/bin")).unwrap();
    std::fs::write(home.join("bin/claude"), b"#!/bin/sh\n").unwrap();
    std::fs::write(home.join(".local/bin/claude"), b"#!/bin/sh\n").unwrap();

    let installs = scan_home(&home);
    let scoped: Vec<Install> = installs_under(&installs, &home)
        .into_iter()
        .cloned()
        .collect();
    let registry = Registry::from_installs(&scoped);

    // Two files, one family and scope: the registry must fold them into one install pair
    // (a same-path duplicate is no longer produced — `scan_cargo_bin` walks only
    // `.cargo/bin`, since `scan_home` covers `bin`/`.local/bin` itself).
    assert!(
        scoped.len() > 1,
        "the same binary is scanned from both PATH dirs"
    );
    assert_eq!(
        registry.counts.installs, 1,
        "same family and scope is one install pair"
    );
    assert_eq!(registry.counts.families, 1);

    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn a_fake_home_does_not_claim_another_family() {
    for family in FAMILIES {
        let home = fixture_home(family);
        let installs = scan_home(&home);
        let foreign: Vec<String> = installs_under(&installs, &home)
            .into_iter()
            .filter_map(|install| install.family.clone())
            .filter(|found| found != family)
            .collect();

        assert!(
            foreign.is_empty(),
            "{family}: fixture home claims foreign families {foreign:?}"
        );
    }
}

#[test]
fn the_negative_home_reports_zero_installs() {
    let empty = std::env::temp_dir().join(format!("agenthound-negative-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&empty);
    std::fs::create_dir_all(&empty).unwrap();

    let installs = scan_home(&empty);
    let scoped = installs_under(&installs, &empty);
    let registry =
        Registry::from_installs(&scoped.iter().map(|i| (*i).clone()).collect::<Vec<_>>());

    println!(
        "negative home: entries_under_home={} agent_families={:?}",
        scoped.len(),
        agent_families(&scoped.iter().map(|i| (*i).clone()).collect::<Vec<_>>())
    );

    assert!(
        scoped.is_empty(),
        "an empty home must produce no install entries, found {}",
        scoped.len()
    );
    assert_eq!(
        registry.counts.families, 0,
        "an empty home must report no agent family"
    );
    assert_eq!(
        registry.counts.installs, 0,
        "an empty home must report zero installs"
    );

    let _ = std::fs::remove_dir_all(&empty);
}
