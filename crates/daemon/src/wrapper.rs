//! ADR-0012 §3–§4: the terminal wrapper's one shell block and its PATH shim.
//!
//! One delimited, versioned block per shell config, found by its two marker lines, so removal is
//! the exact inverse of installation: delete that region and the shim files, and the home is
//! byte-identical to what it was. Nothing here touches a file the caller did not name, and
//! nothing lives outside the block.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// The block's first line. Versioned so a future block can be recognised before it is edited.
pub const START: &str = "# >>> agenthound wrapper (managed, v1) >>>";
/// The block's last line.
pub const END: &str = "# <<< agenthound wrapper <<<";
/// The line every shim we wrote carries, and the only thing `remove` will delete from the shim dir.
pub const SHIM_MARK: &str =
    "# agenthound wrapper (managed): remove with `agenthound wrapper remove`";

/// The shell whose config gets the block (ADR-0012 §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
    /// `$SHELL` is none of the three: the shim installs, the config is left alone.
    Unknown,
}

impl Shell {
    /// From `$SHELL`'s basename: `/usr/bin/zsh` → zsh.
    pub fn from_env(value: Option<&str>) -> Self {
        match value
            .map(|value| value.rsplit('/').next().unwrap_or(value))
            .unwrap_or("")
        {
            "bash" => Shell::Bash,
            "zsh" => Shell::Zsh,
            "fish" => Shell::Fish,
            _ => Shell::Unknown,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
            Shell::Unknown => "unknown",
        }
    }
}

/// Where the block and the shims go on this machine.
#[derive(Clone, Debug)]
pub struct Layout {
    pub shell: Shell,
    /// The home the config belongs to; `install` refuses a path that is not a directory.
    pub home: PathBuf,
    /// `$HOME/.bashrc`, `${ZDOTDIR:-$HOME}/.zshrc`, `${XDG_CONFIG_HOME:-$HOME/.config}/fish/config.fish`,
    /// or `None` for a shell we do not edit.
    pub config: Option<PathBuf>,
    /// `${XDG_DATA_HOME:-$HOME/.local/share}/agenthound/bin`.
    pub shim_dir: PathBuf,
}

impl Layout {
    /// The layout this process's environment names. Tests pass their own directories instead.
    pub fn from_env() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let data = std::env::var_os("XDG_DATA_HOME")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local").join("share"));
        Self::new(
            &home,
            &data,
            std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from),
            std::env::var_os("ZDOTDIR").map(PathBuf::from),
            Shell::from_env(std::env::var("SHELL").ok().as_deref()),
        )
    }

    pub fn new(
        home: &Path,
        xdg_data: &Path,
        xdg_config: Option<PathBuf>,
        zdotdir: Option<PathBuf>,
        shell: Shell,
    ) -> Self {
        let config_home = xdg_config.unwrap_or_else(|| home.join(".config"));
        let config = match shell {
            Shell::Bash => Some(home.join(".bashrc")),
            Shell::Zsh => Some(zdotdir.unwrap_or_else(|| home.to_path_buf()).join(".zshrc")),
            Shell::Fish => Some(config_home.join("fish").join("config.fish")),
            Shell::Unknown => None,
        };
        Self {
            shell,
            home: home.to_path_buf(),
            config,
            shim_dir: xdg_data.join("agenthound").join("bin"),
        }
    }
}

/// What `wrapper.status` answers, and what an install/remove reports back.
#[derive(Clone, Debug)]
pub struct Report {
    pub installed: bool,
    pub shell: String,
    pub files: Vec<FileReport>,
    pub shim_dir: String,
    pub families: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct FileReport {
    pub path: String,
    /// Present and holding the current block.
    pub block: bool,
    /// A command of this name is already a function or alias in the file.
    pub shadows: bool,
    pub bytes: usize,
}

impl Report {
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "installed": self.installed,
            "shell": self.shell,
            "shim_dir": self.shim_dir,
            "families": self.families,
            "files": self.files.iter().map(|file| serde_json::json!({
                "path": file.path,
                "block": file.block,
                "shadows": file.shadows,
                "bytes": file.bytes,
            })).collect::<Vec<_>>(),
        })
    }
}

/// The block for this shell: the PATH line and one function per wrapped family, all inside the
/// markers, so removal takes the PATH edit with it (ADR-0012 §3).
pub fn block(shell: Shell, families: &[String]) -> String {
    let mut out = String::new();
    out.push_str(START);
    out.push('\n');
    match shell {
        Shell::Bash | Shell::Zsh => {
            out.push_str("case \":$PATH:\" in\n");
            out.push_str("    *\":${XDG_DATA_HOME:-$HOME/.local/share}/agenthound/bin:\"*) ;;\n");
            out.push_str("    *) PATH=\"${XDG_DATA_HOME:-$HOME/.local/share}/agenthound/bin:$PATH\"; export PATH ;;\n");
            out.push_str("esac\n");
            for family in families {
                out.push_str(&format!(
                    "{family}() {{ agenthound run -- {family} \"$@\"; }}\n"
                ));
            }
        }
        Shell::Fish => {
            out.push_str("set -l ah_bin (test -n \"$XDG_DATA_HOME\"; and echo \"$XDG_DATA_HOME\"; or echo \"$HOME/.local/share\")/agenthound/bin\n");
            out.push_str("contains -- $ah_bin $PATH; or set -gx PATH $ah_bin $PATH\n");
            for family in families {
                out.push_str(&format!(
                    "function {family}\n    agenthound run -- {family} $argv\nend\n"
                ));
            }
        }
        Shell::Unknown => {}
    }
    out.push_str(END);
    out.push('\n');
    out
}

/// One shim: the same launch the shell function makes, for terminals the function does not reach.
pub fn shim(family: &str) -> String {
    format!("#!/bin/sh\n{SHIM_MARK}\nexec agenthound run -- {family} \"$@\"\n")
}

/// Read the state without writing anything.
pub fn status(layout: &Layout, families: &[String]) -> Result<Report, String> {
    let mut files = Vec::new();
    if let Some(path) = &layout.config {
        let text = fs::read_to_string(path).unwrap_or_default();
        files.push(FileReport {
            path: path.display().to_string(),
            block: has_current_block(&text),
            shadows: families.iter().any(|family| shadows(&text, family)),
            bytes: text.len(),
        });
    }
    let installed = files.iter().all(|file| file.block)
        && !files.is_empty()
        && families
            .iter()
            .all(|family| layout.shim_dir.join(family).exists());
    Ok(Report {
        installed,
        shell: layout.shell.name().to_string(),
        files,
        shim_dir: layout.shim_dir.display().to_string(),
        families: families.to_vec(),
    })
}

/// Write the block and the shims. Every file is checked first, so a refusal writes nothing.
pub fn install(layout: &Layout, families: &[String]) -> Result<Report, String> {
    if !layout.home.is_dir() {
        return Err(format!(
            "$HOME is not a directory: {}",
            layout.home.display()
        ));
    }
    if families.is_empty() {
        return Err("nothing to wrap: name at least one agent family".to_string());
    }
    let text = block(layout.shell, families);

    // Check every file before writing any: a config with someone else's markers must leave the
    // shim dir untouched too.
    if let Some(path) = &layout.config
        && let Some(existing) = read(path)?
    {
        check_markers(&existing, path)?;
    }

    if let Some(path) = &layout.config {
        let existing = read(path)?.unwrap_or_default();
        write_atomic(path, &with_block(&existing, &text))?;
    }
    fs::create_dir_all(&layout.shim_dir)
        .map_err(|error| format!("{}: {error}", layout.shim_dir.display()))?;
    for family in families {
        let path = layout.shim_dir.join(family);
        write_atomic(&path, &shim(family))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("{}: {error}", path.display()))?;
        }
    }
    status(layout, families)
}

/// Undo [`install`]: delete the block region and the shims we wrote. Idempotent.
pub fn remove(layout: &Layout) -> Result<(bool, Report), String> {
    let mut removed = false;
    if let Some(path) = &layout.config
        && let Some(existing) = read(path)?
        && let Some(next) = without_block(&existing)
    {
        if next.is_empty() {
            // The file held nothing but our block: it did not exist before, so it goes.
            fs::remove_file(path).map_err(|error| format!("{}: {error}", path.display()))?;
        } else {
            write_atomic(path, &next)?;
        }
        removed = true;
    }
    if layout.shim_dir.is_dir() {
        for entry in fs::read_dir(&layout.shim_dir)
            .map_err(|error| format!("{}: {error}", layout.shim_dir.display()))?
            .flatten()
        {
            let path = entry.path();
            let ours = fs::read_to_string(&path)
                .map(|text| text.contains(SHIM_MARK))
                .unwrap_or(false);
            if ours {
                fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))?;
                removed = true;
            }
        }
        let _ = fs::remove_dir(&layout.shim_dir);
    }
    let report = status(layout, &[])?;
    Ok((removed, report))
}

fn read(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

/// A file with our start marker but no end marker, or the end before the start, is someone
/// else's text that happens to mention us: refuse instead of editing around it (ADR-0012 §4).
fn check_markers(text: &str, path: &Path) -> Result<(), String> {
    let start = text.find(START);
    let end = text.find(END);
    match (start, end) {
        (None, None) => Ok(()),
        (Some(start), Some(end)) if end > start => Ok(()),
        _ => Err(format!(
            "{} holds an agenthound marker it does not recognise (ADR-0012 §3); it was not edited",
            path.display()
        )),
    }
}

fn has_current_block(text: &str) -> bool {
    matches!((text.find(START), text.find(END)), (Some(start), Some(end)) if end > start)
}

/// A command of this name already defined as a function or alias in the file.
fn shadows(text: &str, family: &str) -> bool {
    let function = format!("{family}() {{");
    let alias = format!("alias {family}=");
    text.lines().any(|line| {
        line.trim_start().starts_with(&function) || line.trim_start().starts_with(&alias)
    })
}

/// Replace the block in place, or append it after exactly one blank line.
fn with_block(existing: &str, text: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(START), existing.find(END))
        && end > start
    {
        let mut tail = end + END.len();
        if existing[tail..].starts_with('\n') {
            tail += 1;
        }
        return format!("{}{}{}", &existing[..start], text, &existing[tail..]);
    }
    if existing.is_empty() {
        return text.to_string();
    }
    let mut next = existing.to_string();
    if !next.ends_with('\n') {
        next.push('\n');
    }
    next.push('\n');
    next.push_str(text);
    next
}

/// The exact inverse of [`with_block`]: the region, plus the one newline that separated it.
fn without_block(existing: &str) -> Option<String> {
    let start = existing.find(START)?;
    let end = existing.find(END)?;
    if end < start {
        return None;
    }
    let mut tail = end + END.len();
    if existing[tail..].starts_with('\n') {
        tail += 1;
    }
    let mut head = start;
    if existing[..start].ends_with("\n\n") {
        head -= 1;
    }
    Some(format!("{}{}", &existing[..head], &existing[tail..]))
}

fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("agenthound-{}", std::process::id()));
    let mut file = fs::File::create(&tmp).map_err(|error| format!("{}: {error}", tmp.display()))?;
    file.write_all(text.as_bytes())
        .map_err(|error| format!("{}: {error}", tmp.display()))?;
    file.sync_all()
        .map_err(|error| format!("{}: {error}", tmp.display()))?;
    fs::rename(&tmp, path).map_err(|error| format!("{}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ah-wrap-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The block is one region with both markers, and the families get one function each.
    #[test]
    fn wrapper_block_is_delimited_and_names_each_family() {
        let text = block(Shell::Bash, &["claude".to_string(), "codex".to_string()]);
        assert!(text.starts_with(START));
        assert!(text.trim_end().ends_with(END));
        assert!(text.contains("claude() { agenthound run -- claude \"$@\"; }"));
        assert!(text.contains("codex() { agenthound run -- codex \"$@\"; }"));
        assert!(text.contains("PATH="));
    }

    /// Install then remove returns the file's bytes exactly, created files included.
    #[test]
    fn wrapper_block_round_trips_byte_for_byte() {
        let dir = dir("round-trip");
        let home = dir.join("home");
        fs::create_dir_all(&home).unwrap();
        let layout = Layout::new(
            &home,
            &dir.join("data"),
            Some(dir.join("config")),
            None,
            Shell::Bash,
        );
        let path = layout.config.clone().unwrap();

        let original = b"alias ll='ls -l'\nexport EDITOR=vi\n";
        fs::write(&path, original).unwrap();
        install(&layout, &["claude".to_string()]).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(START));
        assert!(layout.shim_dir.join("claude").exists());
        remove(&layout).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original.to_vec());

        // A file that held only our block did not exist before, so removal deletes it.
        let other = Layout::new(
            &home,
            &dir.join("data"),
            Some(dir.join("config")),
            None,
            Shell::Fish,
        );
        let fish = other.config.clone().unwrap();
        assert!(!fish.exists());
        install(&other, &["claude".to_string()]).unwrap();
        remove(&other).unwrap();
        assert!(!fish.exists(), "a created config must go with the block");
        let _ = fs::remove_dir_all(&dir);
    }

    /// A file with half of our markers is refused, and nothing is written.
    #[test]
    fn wrapper_block_refuses_foreign_markers() {
        let dir = dir("foreign");
        let home = dir.join("home");
        fs::create_dir_all(&home).unwrap();
        let layout = Layout::new(
            &home,
            &dir.join("data"),
            Some(dir.join("config")),
            None,
            Shell::Bash,
        );
        let path = layout.config.clone().unwrap();
        let text = format!("echo hi\n{END}\n");
        fs::write(&path, &text).unwrap();
        assert!(install(&layout, &["claude".to_string()]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        assert!(!layout.shim_dir.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// Installing twice leaves one block, not two.
    #[test]
    fn wrapper_block_install_is_idempotent() {
        let dir = dir("twice");
        let home = dir.join("home");
        fs::create_dir_all(&home).unwrap();
        let layout = Layout::new(
            &home,
            &dir.join("data"),
            Some(dir.join("config")),
            None,
            Shell::Zsh,
        );
        let path = layout.config.clone().unwrap();
        fs::write(&path, "export PATH=$PATH\n").unwrap();
        install(&layout, &["claude".to_string()]).unwrap();
        let once = fs::read(&path).unwrap();
        install(&layout, &["claude".to_string()]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), once);
        let _ = fs::remove_dir_all(&dir);
    }
}
