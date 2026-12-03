//! T-012: `agenthound agents` prints the resolved registry.
//!
//! Verify: `cargo run -p cli -- agents` on a fake home (T-014's `tests/fixtures/homes`).
//! The output is one table with no host or timestamp, so these assertions are exact.

use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture_home(family: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/homes")
        .join(family)
}

/// Run the real binary with `HOME` pointed at `home`, as the card's Verify does.
fn run_agents(home: &Path) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_agenthound"))
        .arg("agents")
        .env("HOME", home)
        .output()
        .expect("run agenthound agents");
    assert!(
        output.status.success(),
        "agents exited with {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("stdout is utf-8")
}

#[test]
fn agents_lists_the_family_of_a_fake_home() {
    let out = run_agents(&fixture_home("claude-code"));
    let lines: Vec<&str> = out.lines().collect();
    assert!(!lines.is_empty(), "expected a table, got nothing");

    let header: Vec<&str> = lines[0].split_whitespace().collect();
    assert_eq!(header, ["FAMILY", "PATH", "VERSION", "SHADOW"]);

    let rows = &lines[1..];
    assert!(!rows.is_empty(), "expected at least one install: {out}");
    for row in rows {
        assert!(
            row.starts_with("claude-code "),
            "only the fixture family may appear: {row}"
        );
        assert!(row.ends_with(" no"), "nothing is shadow here: {row}");
    }
    assert!(
        rows.iter().any(|row| row.contains(".cargo/bin/claude")),
        "the fixture binary is listed: {out}"
    );
    assert!(!out.contains("codex"), "no other family leaks in: {out}");
}

#[test]
fn agents_prints_nothing_for_an_empty_home() {
    let home = std::env::temp_dir().join(format!("ah-agents-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).expect("create the empty home");

    let out = run_agents(&home);
    assert_eq!(out, "", "an empty home has no rows and no header");

    std::fs::remove_dir_all(&home).expect("clean up the empty home");
}

#[test]
fn agents_accepts_an_explicit_home() {
    let home = fixture_home("codex");
    let output = Command::new(env!("CARGO_BIN_EXE_agenthound"))
        .args(["agents", "--home"])
        .arg(&home)
        .env("HOME", "/nonexistent")
        .output()
        .expect("run agenthound agents --home");
    assert!(output.status.success());
    let out = String::from_utf8(output.stdout).expect("stdout is utf-8");
    assert!(out.contains("codex"), "--home overrides $HOME: {out}");
    assert!(!out.contains("claude-code"), "only the named home: {out}");
}
