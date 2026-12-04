use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::signature::{Signature, default_signatures};

/// Cheap change token for one path: one `stat`, no hashing.
///
/// Seconds alone are blind to a same-size rewrite inside a second, so the nanosecond part of
/// `mtime` and the ctime (which any write or metadata change bumps) are recorded too.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Fingerprint {
    pub mtime: Option<i64>,
    pub mtime_nsec: Option<i64>,
    pub ctime: Option<i64>,
    pub ctime_nsec: Option<i64>,
    pub size: Option<u64>,
    pub inode: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Install {
    pub family: Option<String>,
    pub path: PathBuf,
    pub scope: String,
    pub status: String,
    pub confidence: String,
    pub binary: Option<String>,
    pub fingerprint: Fingerprint,
}

/// Read the mtime (seconds + nanoseconds), ctime and size/inode fingerprint for a path.
/// All of it comes from the one `metadata` call already made here.
fn fingerprint(path: &Path) -> Option<Fingerprint> {
    let meta = fs::metadata(path).ok()?;
    Some(Fingerprint {
        mtime: Some(meta.mtime()),
        mtime_nsec: Some(meta.mtime_nsec()),
        ctime: Some(meta.ctime()),
        ctime_nsec: Some(meta.ctime_nsec()),
        size: Some(meta.len()),
        inode: Some(meta.ino()),
    })
}

/// A file that was examined but matched no family signature. Diagnostics only: it never
/// becomes an `Install` and never counts in the registry (`docs/inventory.md` §6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub path: PathBuf,
    pub scope: String,
    pub binary: String,
}

/// Scan a single directory: files matching a family become `Install`s, the rest are
/// returned as candidates. A directory such as `/usr/bin` must not turn every file it
/// holds into a claimed install.
fn scan_dir_split(dir: &Path, scope: &str, sigs: &[Signature]) -> (Vec<Install>, Vec<Candidate>) {
    let mut out = Vec::new();
    let mut candidates = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (out, candidates);
    };
    for e in entries.flatten() {
        let path = e.path();
        if !path.is_file() {
            continue;
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        // skip well-known dirs that are not binaries
        if name.starts_with('.') && name != "." {
            continue;
        }
        let Some(fam) = family_for_binary(&name, sigs) else {
            candidates.push(Candidate {
                path: path.clone(),
                scope: scope.to_string(),
                binary: name,
            });
            continue;
        };
        let fp = fingerprint(&path).unwrap_or_default();
        out.push(Install {
            family: Some(fam),
            path: path.clone(),
            scope: scope.to_string(),
            status: "installed".to_string(),
            confidence: "confirmed".to_string(),
            binary: Some(name),
            fingerprint: fp,
        });
    }
    (out, candidates)
}

/// Family-bearing installs from one directory; see [`scan_dir_split`].
fn scan_dir(dir: &Path, scope: &str, sigs: &[Signature]) -> Vec<Install> {
    scan_dir_split(dir, scope, sigs).0
}

/// Resolve a binary name to a family using the seeded signatures.
fn family_for_binary(name: &str, sigs: &[Signature]) -> Option<String> {
    for s in sigs {
        if s.binaries.iter().any(|b| b == name) {
            return Some(s.family.clone());
        }
    }
    None
}

/// Scanners: each maps a set of directories under `home` (or fixed system paths) to a scope string.
fn scan_dirs(home: &Path, dirs: &[(&str, &str)], sigs: &[Signature]) -> Vec<Install> {
    let mut out = Vec::new();
    for (dir, scope) in dirs {
        let d = home.join(*dir);
        out.extend(scan_dir(&d, scope, sigs));
    }
    out
}

/// System-wide scanners that look outside `home` (kept simple).
fn scan_system_dirs(sigs: &[Signature]) -> Vec<Install> {
    let mut out = Vec::new();
    // brew-like paths (kept minimal)
    for d in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
        out.extend(scan_dir(Path::new(d), "system", sigs));
    }
    out
}

/// Scan cargo's ~/.cargo/bin directory. `bin` and `.local/bin` are `scan_home`'s curated
/// dirs already; walking them here too would report every file twice.
pub fn scan_cargo_bin(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    scan_dirs(home, &[(".cargo/bin", "cargo")], &sigs)
}

/// Scan npm global installs under the home directory.
pub fn scan_npm_global(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    let mut out = Vec::new();
    for d in [".npm-global/bin", ".npm/bin"] {
        out.extend(scan_dirs(home, &[(d, "npm")], &sigs));
    }
    let nd = home.join("lib/node_modules");
    if let Ok(entries) = fs::read_dir(&nd) {
        for e in entries.flatten() {
            let ndbin = e.path().join("bin");
            if !ndbin.is_dir() {
                continue;
            }
            if let Ok(bins) = fs::read_dir(&ndbin) {
                for b in bins.flatten() {
                    let p = b.path();
                    if !p.is_file() {
                        continue;
                    }
                    let name = p
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    let Some(fam) = family_for_binary(&name, &sigs) else {
                        continue;
                    };
                    out.push(Install {
                        family: Some(fam),
                        path: p.clone(),
                        scope: "npm".to_string(),
                        status: "installed".to_string(),
                        confidence: "confirmed".to_string(),
                        binary: Some(name),
                        fingerprint: fingerprint(&p).unwrap_or_default(),
                    });
                }
            }
        }
    }
    out
}

/// Scan brew‑like system directories.
pub fn scan_brew(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    let mut out = Vec::new();
    for d in ["homebrew/bin", ".linuxbrew/bin"] {
        out.extend(scan_dirs(home, &[(d, "brew")], &sigs));
    }
    out.extend(scan_system_dirs(&sigs));
    out
}

/// Scan pipx venv bin directories under home.
pub fn scan_pipx(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    let mut out = Vec::new();
    let venvs = home.join(".local/pipx/venvs");
    if let Ok(entries) = fs::read_dir(&venvs) {
        for e in entries.flatten() {
            let bin_dir = e.path().join("bin");
            if bin_dir.is_dir() {
                out.extend(scan_dir(&bin_dir, "pipx", &sigs));
            }
        }
    }
    out
}

/// Scan editor extensions (VS Code, Cursor) under home.
pub fn scan_editor_extensions(home: &Path) -> Vec<Install> {
    let mut out = Vec::new();
    let sigs = default_signatures();
    for dir in [".vscode/extensions", ".cursor/extensions"] {
        if let Ok(entries) = fs::read_dir(home.join(dir)) {
            for e in entries.flatten() {
                let path = e.path();
                if path.is_dir() {
                    let name = path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_string();
                    // only keep extensions that map to a known family
                    let fam = if name.to_lowercase().contains("cursor") {
                        Some("cursor".to_string())
                    } else if name.to_lowercase().contains("claude") {
                        Some("claude-code".to_string())
                    } else {
                        None
                    };
                    if fam
                        .as_ref()
                        .map(|f| sigs.iter().any(|s| s.family == *f))
                        .unwrap_or(false)
                    {
                        out.push(Install {
                            family: fam,
                            path: path.clone(),
                            scope: "editor".to_string(),
                            status: "installed".to_string(),
                            confidence: "confirmed".to_string(),
                            binary: None,
                            fingerprint: fingerprint(&path).unwrap_or_default(),
                        });
                    }
                }
            }
        }
    }
    out
}

/// Scan config dirs (~/.claude, ~/.codex, etc.) under home.
pub fn scan_config_dirs(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    let mut out = Vec::new();
    for s in &sigs {
        for d in &s.config_dirs {
            let path = if let Some(rest) = d.strip_prefix("~/") {
                home.join(rest)
            } else {
                PathBuf::from(d)
            };
            if path.exists() {
                let fp = fingerprint(&path).unwrap_or_default();
                out.push(Install {
                    family: Some(s.family.clone()),
                    path,
                    scope: "config".to_string(),
                    status: "remnant".to_string(),
                    confidence: "inferred".to_string(),
                    binary: None,
                    fingerprint: fp,
                });
            }
        }
    }
    out
}

/// Files the scanners looked at and could not attribute to a family, over the same
/// directories `scan_home` walks. Kept for diagnosis only — never counted (§6).
pub fn scan_candidates(home: &Path) -> Vec<Candidate> {
    let sigs = default_signatures();
    let mut dirs: Vec<(PathBuf, String)> = [
        ("bin", "user"),
        (".local/bin", "user"),
        (".cargo/bin", "cargo"),
        (".npm-global/bin", "npm"),
        (".npm/bin", "npm"),
        ("homebrew/bin", "brew"),
        (".linuxbrew/bin", "brew"),
    ]
    .into_iter()
    .map(|(dir, scope)| (home.join(dir), scope.to_string()))
    .collect();
    if let Ok(entries) = fs::read_dir(home.join(".local/pipx/venvs")) {
        for e in entries.flatten() {
            let bin_dir = e.path().join("bin");
            if bin_dir.is_dir() {
                dirs.push((bin_dir, "pipx".to_string()));
            }
        }
    }
    for dir in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
        dirs.push((PathBuf::from(dir), "system".to_string()));
    }

    let mut out = Vec::new();
    for (dir, scope) in dirs {
        out.extend(scan_dir_split(&dir, &scope, &sigs).1);
    }
    out
}

/// Scan the whole home directory: PATH, npm, cargo, brew, pipx, editor extensions, config dirs.
pub fn scan_home(home: &Path) -> Vec<Install> {
    let sigs = default_signatures();
    let mut out = Vec::new();
    // curated user dirs
    out.extend(scan_dirs(
        home,
        &[("bin", "user"), (".local/bin", "user")],
        &sigs,
    ));
    out.extend(scan_cargo_bin(home));
    out.extend(scan_npm_global(home));
    out.extend(scan_brew(home));
    out.extend(scan_pipx(home));
    out.extend(scan_editor_extensions(home));
    out.extend(scan_config_dirs(home));
    out
}

// aliases
pub fn scan(home: &Path) -> Vec<Install> {
    scan_home(home)
}
pub fn scan_all(home: &Path) -> Vec<Install> {
    scan_home(home)
}
pub fn candidates(home: &Path) -> Vec<Candidate> {
    scan_candidates(home)
}
