use std::fs;
use std::os::unix::fs::PermissionsExt;

use inventory::scan_home;

#[test]
fn scan_finds_cargo_binary_and_config() {
    let dir = std::env::temp_dir().join("agenthound-scan-home");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".cargo/bin")).unwrap();
    fs::create_dir_all(dir.join(".claude")).unwrap();

    // fake claude binary
    let bin = dir.join(".cargo/bin/claude");
    fs::write(&bin, "#!/bin/sh\n").unwrap();
    let mut perms = fs::metadata(&bin).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&bin, perms).unwrap();

    let installs = scan_home(&dir);
    assert!(!installs.is_empty());
    let claude = installs
        .iter()
        .find(|i| i.binary.as_deref() == Some("claude"));
    assert!(claude.is_some());
    assert_eq!(claude.unwrap().family.as_deref(), Some("claude-code"));
    let cfg = installs
        .iter()
        .find(|i| i.scope == "config" && i.family.as_deref() == Some("claude-code"));
    assert!(cfg.is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn scan_fingerprint_populated() {
    let dir = std::env::temp_dir().join("agenthound-scan-fp");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".cargo/bin")).unwrap();
    let bin = dir.join(".cargo/bin/codex");
    fs::write(&bin, "x").unwrap();
    let installs = scan_home(&dir);
    let codex = installs
        .iter()
        .find(|i| i.binary.as_deref() == Some("codex"))
        .unwrap();
    assert!(codex.fingerprint.size.is_some());
    assert!(codex.fingerprint.inode.is_some());
    let _ = fs::remove_dir_all(&dir);
}
