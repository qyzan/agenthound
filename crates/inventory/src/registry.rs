use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::scan::Install;
use crate::signature::default_signatures;

#[derive(Clone, Debug)]
pub struct RegistryEntry {
    pub family: Option<String>,
    pub scope: String,
    pub path: PathBuf,
    pub status: String,
    pub confidence: String,
    pub surface: Option<String>,
    pub credentialed: bool,
    pub mcp: bool,
    pub approved: bool,
    pub running: bool,
    pub shadow: bool,
    /// The version the install reports, when something resolved one. No resolver fills this
    /// yet (`docs/inventory.md` §5 names `version_cmd`, which the scan state machine will run
    /// in T-013), so it is `None` and the CLI prints `-`.
    pub version: Option<String>,
}

impl RegistryEntry {
    pub fn from_install(inst: &Install) -> Self {
        let sigs = default_signatures();
        let surface = inst
            .family
            .as_ref()
            .and_then(|f| sigs.iter().find(|s| s.family == *f))
            .and_then(|s| s.surfaces.first().cloned());
        Self {
            family: inst.family.clone(),
            scope: inst.scope.clone(),
            path: inst.path.clone(),
            status: inst.status.clone(),
            confidence: inst.confidence.clone(),
            surface,
            credentialed: false,
            mcp: false,
            approved: true,
            running: false,
            shadow: false,
            version: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RegistryCounts {
    pub families: usize,
    pub installs: usize,
    pub running: usize,
    pub shell_capable: usize,
    pub credentialed: usize,
    pub mcp_servers: usize,
    pub unapproved: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Registry {
    pub entries: Vec<RegistryEntry>,
    pub counts: RegistryCounts,
}

impl Registry {
    pub fn from_installs(installs: &[Install]) -> Self {
        let entries: Vec<RegistryEntry> =
            installs.iter().map(RegistryEntry::from_install).collect();
        Self::resolve(&entries)
    }

    pub fn resolve(entries: &[RegistryEntry]) -> Self {
        // dedupe by (family, scope, realpath)
        let mut map: BTreeMap<(Option<String>, String, PathBuf), RegistryEntry> = BTreeMap::new();
        for e in entries {
            let key = (e.family.clone(), e.scope.clone(), realpath(&e.path));
            if let Some(existing) = map.get(&key) {
                if rank(&e.status) > rank(&existing.status) {
                    map.insert(key, e.clone());
                }
            } else {
                map.insert(key, e.clone());
            }
        }
        let entries: Vec<RegistryEntry> = map.into_values().collect();
        let counts = count(&entries);
        Self { entries, counts }
    }

    pub fn families(&self) -> usize {
        self.counts.families
    }
    pub fn installs(&self) -> usize {
        self.counts.installs
    }
    pub fn running(&self) -> usize {
        self.counts.running
    }
    pub fn shell_capable(&self) -> usize {
        self.counts.shell_capable
    }
    pub fn credentialed(&self) -> usize {
        self.counts.credentialed
    }
    pub fn mcp_servers(&self) -> usize {
        self.counts.mcp_servers
    }
    pub fn unapproved(&self) -> usize {
        self.counts.unapproved
    }
}

fn realpath(p: &Path) -> PathBuf {
    fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn rank(status: &str) -> u8 {
    match status {
        "confirmed" | "installed" => 5,
        "stale" => 4,
        "remnant" => 3,
        "runtime-only" => 2,
        "candidate" => 1,
        _ => 0,
    }
}

fn count(entries: &[RegistryEntry]) -> RegistryCounts {
    let mut families = BTreeSet::new();
    // `installs` is `(family, scope)` pairs (`docs/inventory.md` §6); an entry with no
    // family is a scan candidate, not an install.
    let mut install_pairs = BTreeSet::new();
    let mut running_families = BTreeSet::new();
    let mut shell_families = BTreeSet::new();
    let mut cred_families = BTreeSet::new();
    let mut mcp = 0usize;
    let mut unapproved = 0usize;
    for e in entries {
        let is_remnant = e.status == "remnant" || e.status == "candidate";
        if let Some(f) = &e.family {
            install_pairs.insert((f.clone(), e.scope.clone()));
            if !is_remnant {
                families.insert(f.clone());
            }
        }
        if e.running {
            if let Some(f) = &e.family {
                running_families.insert(f.clone());
            }
        }
        if !is_remnant {
            if let Some(surf) = &e.surface {
                if surf == "cli" || surf == "ide" {
                    if let Some(f) = &e.family {
                        shell_families.insert(f.clone());
                    }
                }
            }
        }
        if e.credentialed {
            if let Some(f) = &e.family {
                cred_families.insert(f.clone());
            }
        }
        if e.mcp {
            mcp += 1;
        }
        if !e.approved || e.shadow {
            unapproved += 1;
        }
    }
    RegistryCounts {
        families: families.len(),
        installs: install_pairs.len(),
        running: running_families.len(),
        shell_capable: shell_families.len(),
        credentialed: cred_families.len(),
        mcp_servers: mcp,
        unapproved,
    }
}

// aliases
pub fn resolve(entries: &[RegistryEntry]) -> Registry {
    Registry::resolve(entries)
}
pub fn resolve_installs(installs: &[Install]) -> Registry {
    Registry::from_installs(installs)
}
pub fn dedupe(entries: &[RegistryEntry]) -> Vec<RegistryEntry> {
    Registry::resolve(entries).entries
}
