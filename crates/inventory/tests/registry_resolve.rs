use inventory::{Registry, RegistryEntry};

#[test]
fn registry_dedupes_by_family_scope_path() {
    let entries = vec![
        RegistryEntry {
            family: Some("claude-code".to_string()),
            scope: "user".to_string(),
            path: "/tmp/claude".into(),
            status: "candidate".to_string(),
            confidence: "inferred".to_string(),
            surface: Some("cli".to_string()),
            credentialed: true,
            mcp: false,
            approved: true,
            running: true,
            shadow: false,
            version: None,
        },
        RegistryEntry {
            family: Some("claude-code".to_string()),
            scope: "user".to_string(),
            path: "/tmp/claude".into(),
            status: "installed".to_string(),
            confidence: "confirmed".to_string(),
            surface: Some("cli".to_string()),
            credentialed: true,
            mcp: false,
            approved: false,
            running: true,
            shadow: true,
            version: None,
        },
    ];
    let reg = Registry::resolve(&entries);
    assert_eq!(reg.entries.len(), 1);
    assert_eq!(reg.entries[0].status, "installed");
    assert!(reg.entries[0].shadow);
    assert_eq!(reg.counts.families, 1);
    assert_eq!(reg.counts.installs, 1);
    assert_eq!(reg.counts.running, 1);
    assert_eq!(reg.counts.shell_capable, 1);
    assert_eq!(reg.counts.credentialed, 1);
    assert_eq!(reg.counts.unapproved, 1);
}

#[test]
fn registry_counts_mcp_and_families() {
    let entries = vec![RegistryEntry {
        family: Some("cursor".to_string()),
        scope: "user".to_string(),
        path: "/tmp/cursor".into(),
        status: "installed".to_string(),
        confidence: "confirmed".to_string(),
        surface: Some("ide".to_string()),
        credentialed: false,
        mcp: true,
        approved: true,
        running: false,
        shadow: false,
        version: None,
    }];
    let reg = Registry::resolve(&entries);
    assert_eq!(reg.counts.mcp_servers, 1);
    assert_eq!(reg.counts.families, 1);
    assert_eq!(reg.counts.shell_capable, 1);
}
