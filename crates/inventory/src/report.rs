use std::io::Write;

use crate::scan::{Fingerprint, Install};
use crate::state::ScanState;

/// Format a single fingerprint as a compact string.
fn format_fingerprint(fp: &Fingerprint) -> String {
    let m = fp.mtime.unwrap_or(0);
    let s = fp.size.unwrap_or(0);
    let i = fp.inode.unwrap_or(0);
    format!("mtime={m} size={s} inode={i}")
}

/// Format a single install entry for display.
fn format_install(inst: &Install) -> String {
    let fam = inst.family.as_deref().unwrap_or("?");
    let bin = inst.binary.as_deref().unwrap_or("?");
    let fp = format_fingerprint(&inst.fingerprint);
    format!("{} | {} | {}", fam, bin, fp)
}

/// Render a summary of the ScanState.
pub fn render_state_summary<W: Write>(w: &mut W, state: &ScanState) -> std::io::Result<()> {
    writeln!(w, "=== Scan State Summary ===")?;
    writeln!(w, "  last_cold:  {:?}", state.last_cold)?;
    writeln!(w, "  last_tick:  {} paths", state.last_tick.len())?;
    writeln!(w, "  changed:    {} paths", state.changed_since_tick.len())?;
    writeln!(w, "  fingerprints: {} stored", state.fingerprints.len())?;
    writeln!(w, "  refresh_requested: {}", state.refresh_requested)?;
    writeln!(w)?;
    Ok(())
}

/// Render a summary of installed packages.
pub fn render_installs_summary<W: Write>(w: &mut W, installs: &[Install]) -> std::io::Result<()> {
    writeln!(w, "=== Installed Packages ===")?;
    if installs.is_empty() {
        writeln!(w, "  (none)")?;
    } else {
        for inst in installs {
            writeln!(w, "  {}", format_install(inst))?;
        }
    }
    writeln!(w)?;
    Ok(())
}

/// Render the full scanner report, combining state and install info.
///
/// This is the main TUI-friendly output function. It prints a compact
/// summary of the current scan state that can be displayed in a terminal.
pub fn render_report<W: Write>(
    w: &mut W,
    state: &ScanState,
    installs: &[Install],
) -> std::io::Result<()> {
    render_state_summary(w, state)?;
    render_installs_summary(w, installs)?;
    Ok(())
}

/// Convenience function that renders the report to stdout.
pub fn print_report(state: &ScanState, installs: &[Install]) -> std::io::Result<()> {
    let mut stdout = std::io::stdout();
    render_report(&mut stdout, state, installs)?;
    stdout.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_fingerprint_has_fields() {
        let fp = Fingerprint {
            mtime: Some(1700000000),
            size: Some(42),
            inode: Some(12345),
            ..Fingerprint::default()
        };
        let s = format_fingerprint(&fp);
        assert!(s.contains("mtime="));
        assert!(s.contains("size="));
        assert!(s.contains("inode="));
    }

    #[test]
    fn format_install_has_fields() {
        let inst = Install {
            family: Some("cursor".to_string()),
            path: std::path::PathBuf::from("/home/user/.cursor/extensions"),
            scope: "ide".to_string(),
            status: "installed".to_string(),
            confidence: "confirmed".to_string(),
            binary: Some("cursor".to_string()),
            fingerprint: Fingerprint {
                mtime: Some(1700000000),
                size: Some(1048576),
                inode: Some(99),
                ..Fingerprint::default()
            },
        };
        let s = format_install(&inst);
        assert!(s.contains("cursor"));
        assert!(s.contains("mtime="));
    }

    #[test]
    fn render_state_summary_empty() {
        let state = ScanState::new();
        let mut out = Vec::new();
        render_state_summary(&mut out, &state).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("last_cold"));
        assert!(text.contains("last_tick"));
        assert!(text.contains("changed"));
        assert!(text.contains("fingerprints"));
    }

    #[test]
    fn render_installs_summary_empty() {
        let installs: Vec<Install> = Vec::new();
        let mut out = Vec::new();
        render_installs_summary(&mut out, &installs).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Installed Packages"));
        assert!(text.contains("(none)"));
    }

    #[test]
    fn render_report_with_data() {
        let mut state = ScanState::new();
        state.mark_cold();

        let installs = vec![Install {
            family: Some("cursor".to_string()),
            path: std::path::PathBuf::from("/home/user/.cursor/extensions"),
            scope: "ide".to_string(),
            status: "installed".to_string(),
            confidence: "confirmed".to_string(),
            binary: Some("cursor".to_string()),
            fingerprint: Fingerprint {
                mtime: Some(1700000000),
                size: Some(1048576),
                inode: Some(99),
                ..Fingerprint::default()
            },
        }];

        let mut out = Vec::new();
        render_report(&mut out, &state, &installs).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Scan State Summary"));
        assert!(text.contains("Installed Packages"));
        assert!(text.contains("cursor"));
        assert!(text.contains("mtime="));
    }
}
