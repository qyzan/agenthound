//! T-204: the probe reads the mask this process actually holds, and the capability it finds
//! selects the source — a fake probe gives both branches without needing the privilege.

use sensors::{Capabilities, ProcessSource};

/// `CAP_NET_ADMIN` is bit 12 of the effective mask.
#[test]
fn capability_present_net_admin_selects_the_connector() {
    let capabilities = Capabilities::from_mask(1 << 12);
    assert!(capabilities.net_admin);
    assert_eq!(
        capabilities.sources().process,
        ProcessSource::Connector,
        "with the capability the kernel reports the events, so /proc is not walked"
    );
    assert!(
        ProcessSource::Connector
            .describe()
            .contains("proc connector"),
        "and the run says so"
    );
}

/// No capabilities: the unprivileged sources stay exactly as they were.
#[test]
fn capability_absent_keeps_the_unprivileged_sources() {
    let capabilities = Capabilities::from_mask(0);
    assert!(!capabilities.net_admin);
    assert!(!capabilities.sys_admin);
    assert_eq!(
        capabilities.sources().process,
        ProcessSource::Poll,
        "without CAP_NET_ADMIN the 5 s poll is still the source"
    );
    assert!(ProcessSource::Poll.describe().contains("procfs poll"));
}

/// `CAP_SYS_ADMIN` alone does not buy the connector: each source needs its own capability.
#[test]
fn capability_sys_admin_alone_does_not_select_the_connector() {
    let capabilities = Capabilities::from_mask(1 << 21);
    assert!(capabilities.sys_admin);
    assert!(!capabilities.net_admin);
    assert_eq!(capabilities.sources().process, ProcessSource::Poll);
}

/// The probe is this process's own `CapEff`, decoded the same way: a run cannot report a
/// capability it does not hold.
#[test]
fn capability_the_probe_matches_this_process_effective_mask() {
    let status = std::fs::read_to_string("/proc/self/status").expect("/proc/self/status");
    let mask = status
        .lines()
        .find_map(|line| line.strip_prefix("CapEff:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .expect("CapEff is a hex mask");
    // T-268: the probe may add a fallback reason, but it never reports a bit the mask lacks.
    let raw = Capabilities::from_mask(mask);
    let probed = Capabilities::probe();
    assert_eq!(
        (probed.net_admin, probed.sys_admin),
        (raw.net_admin, raw.sys_admin)
    );
    if !raw.net_admin {
        assert!(probed.fallback_reason.is_some());
    }
}
