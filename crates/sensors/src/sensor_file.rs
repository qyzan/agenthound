use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Retention class of a file event (`ARCHITECTURE.md` §8, `docs/detection-spec.md` §1.2).
///
/// `Raw` is the 24 h bucket for plain reads of non-secret paths. A `.env` or a credential
/// file is `Secret`, never `Raw`: the event is evidence and must outlive the raw tier, while
/// the value itself is only ever stored as a digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretClass {
    Secret,
    D1,
    D2,
    Raw,
    Incident,
    Unknown,
}

/// Agent configuration directories from `rules/agents/*.toml` (`config_dirs`).
const AGENT_CONFIG_DIRS: &[&str] = &[
    "/.claude/",
    "/.codex/",
    "/.cursor/",
    "/.gemini/",
    "/.aider/",
    "/Application Support/Cursor/",
];

/// Credential files: agent logins, keys and token stores.
const CREDENTIAL_FILES: &[&str] = &[
    ".credentials.json",
    "auth.json",
    "credentials.json",
    ".netrc",
    ".npmrc",
    ".pgpass",
    "id_rsa",
    "id_dsa",
    "id_ecdsa",
    "id_ed25519",
];

impl SecretClass {
    /// How long an event of this class is kept (`ARCHITECTURE.md` §8).
    ///
    /// `Secret` events are evidence (a secret was touched), so they live with the D1/D2
    /// evidence tier rather than the 24 h raw tier — the value itself is never stored.
    pub fn retention(self) -> Duration {
        match self {
            SecretClass::Incident => Duration::from_secs(90 * 24 * 3600),
            SecretClass::Secret | SecretClass::D1 | SecretClass::D2 => {
                Duration::from_secs(30 * 24 * 3600)
            }
            SecretClass::Raw | SecretClass::Unknown => Duration::from_secs(24 * 3600),
        }
    }
}

/// A file event detected by the sensor.
#[derive(Clone, Debug)]
pub struct FileEvent {
    pub path: PathBuf,
    pub secret_class: SecretClass,
    pub detected_at: Instant,
}

/// Debounce state for a single path.
#[derive(Debug)]
pub struct PathDebounce {
    last_reported: Instant,
    interval_ms: u64,
}

impl PathDebounce {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            last_reported: Instant::now() - Duration::from_millis(interval_ms),
            interval_ms,
        }
    }

    pub fn should_report(&mut self) -> bool {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_reported).as_millis() as u64;
        if elapsed >= self.interval_ms {
            self.last_reported = now;
            true
        } else {
            false
        }
    }
}

/// What the sensor remembers about one watched file: its last metadata stamp, plus the
/// per-path debounce that keeps a write burst to one event.
#[derive(Debug)]
struct Watched {
    stamp: Stamp,
    debounce: PathDebounce,
}

/// Cheap change token for a file: one `stat`, at nanosecond resolution plus length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    mtime: i64,
    mtime_nsec: i64,
    len: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some(Stamp {
        mtime: meta.mtime(),
        mtime_nsec: meta.mtime_nsec(),
        len: meta.len(),
    })
}

/// A sensor that watches a directory for file changes.
///
/// A path is reported once when first seen and again only when its stamp changes, with one
/// event per path per debounce window (200 ms), so a write burst is one event.
pub struct SensorFile {
    path: PathBuf,
    interval_ms: u64,
    tx: mpsc::Sender<FileEvent>,
    running: Arc<AtomicBool>,
    /// The directory channel's sender, kept so `stop` can wake a thread blocked on `recv()`
    /// (T-182). Without it the loop would have to time out every 100 ms just to see `running`.
    wake: Option<mpsc::Sender<PathBuf>>,
    /// Told whenever an event is sent, so the daemon's loop can sleep until one arrives (T-183b).
    notify: Option<mpsc::Sender<()>>,
    /// The watcher thread's tid, recorded inside the thread: the quiet test reads its context
    /// switches from `/proc/self/task/<tid>/status` (T-182).
    tid: Arc<AtomicI32>,
}

impl SensorFile {
    pub fn new(path: PathBuf, tx: mpsc::Sender<FileEvent>) -> Self {
        let resolved = if path.is_absolute() {
            path
        } else {
            std::env::var("HOME")
                .map(|h| PathBuf::from(h).join(&path))
                .unwrap_or_else(|_| path)
        };
        Self {
            path: resolved,
            interval_ms: 200,
            tx,
            running: Arc::new(AtomicBool::new(false)),
            wake: None,
            notify: None,
            tid: Arc::new(AtomicI32::new(0)),
        }
    }

    /// The debounce window for one path, in milliseconds.
    pub fn interval_ms(&self) -> u64 {
        self.interval_ms
    }

    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let tx = self.tx.clone();
        let path = self.path.clone();
        let interval_ms = self.interval_ms;
        let tid = Arc::clone(&self.tid);
        let notify = self.notify.clone();
        // Created out here so `stop` holds a sender of its own and can wake the blocked thread.
        let (events_tx, events_rx) = mpsc::channel::<PathBuf>();
        self.wake = Some(events_tx.clone());

        thread::spawn(move || {
            let mut watched: HashMap<PathBuf, Watched> = HashMap::new();
            // The watch is on the directory, not on each file (T-158): an editor or an attacker
            // that replaces a file with a rename-over would leave a per-inode watch dead.
            let Some(watcher) = watch_dir(&path, events_tx) else {
                return;
            };
            // `/proc/thread-self` names this thread's own id, so the quiet test can read its
            // context switches without a libc call or an unsafe block (T-182).
            if let Some(own) = std::fs::read_link("/proc/thread-self")
                .ok()
                .and_then(|link| link.file_name().map(|name| name.to_owned()))
                .and_then(|name| name.to_str().and_then(|name| name.parse().ok()))
            {
                tid.store(own, Ordering::SeqCst);
            }

            // First sight reports each file once — the baseline a fresh start has always
            // reported — and remembers its stamp so the next event is a real change.
            if let Ok(entries) = std::fs::read_dir(&path) {
                for entry in entries.flatten() {
                    if entry.file_type().map_or(true, |ft| !ft.is_file()) {
                        continue;
                    }
                    let file_path = entry.path();
                    if let Some(current) = stamp(&file_path) {
                        report(
                            &mut watched,
                            interval_ms,
                            &tx,
                            file_path,
                            current,
                            notify.as_ref(),
                        );
                    }
                }
            }

            loop {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                // Block until a file is touched: a watcher that wakes ten times a second is a
                // poll (T-182). `stop` sends one probe, and a closed channel ends the loop.
                let Ok(event_path) = events_rx.recv() else {
                    break;
                };
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                if event_path.parent() != Some(path.as_path()) {
                    continue;
                }
                // A vanished file is quiet, as it was while scanning: a removal is not a read.
                let Some(current) = stamp(&event_path) else {
                    continue;
                };
                match watched.get_mut(&event_path) {
                    // A file created after the start, or recreated by a rename-over.
                    None => report(
                        &mut watched,
                        interval_ms,
                        &tx,
                        event_path,
                        current,
                        notify.as_ref(),
                    ),
                    Some(known) if known.stamp != current => {
                        // Fold the write into this window either way: a suppressed change must
                        // not be reported later as a fresh one.
                        known.stamp = current;
                        if known.debounce.should_report() {
                            let _ = tx.send(FileEvent {
                                path: event_path.clone(),
                                secret_class: classify_file(&event_path),
                                detected_at: Instant::now(),
                            });
                            if let Some(notify) = notify.as_ref() {
                                let _ = notify.send(());
                            }
                        }
                    }
                    Some(_) => {}
                }
            }
            drop(watcher);
        });
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        // Wake the thread parked in `recv()`: the flag alone would leave it asleep until the
        // next file was touched. The loop checks the flag before it uses the path.
        if let Some(wake) = self.wake.take() {
            let _ = wake.send(PathBuf::new());
        }
    }

    /// Whether the watcher loop is still running, for `status.get` (T-130).
    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Wake the daemon's loop when this sensor sends an event (T-183b).
    pub fn set_notify(&mut self, notify: mpsc::Sender<()>) {
        self.notify = Some(notify);
    }

    /// The watcher thread's tid, once it is watching; `0` until then (T-182).
    pub fn thread_id(&self) -> i32 {
        self.tid.load(Ordering::SeqCst)
    }
}

/// Report one path once and start its debounce window at this event: a fresh `PathDebounce`
/// starts its clock one interval in the past, which would let the very next change through
/// instead of folding it into this event.
fn report(
    watched: &mut HashMap<PathBuf, Watched>,
    interval_ms: u64,
    tx: &mpsc::Sender<FileEvent>,
    path: PathBuf,
    current: Stamp,
    notify: Option<&mpsc::Sender<()>>,
) {
    let _ = tx.send(FileEvent {
        secret_class: classify_file(&path),
        path: path.clone(),
        detected_at: Instant::now(),
    });
    if let Some(notify) = notify {
        let _ = notify.send(());
    }
    let mut debounce = PathDebounce::new(interval_ms);
    debounce.should_report();
    watched.insert(
        path,
        Watched {
            stamp: current,
            debounce,
        },
    );
}

/// A non-recursive watch on `dir` that sends every touched path, or `None` when the platform
/// has no watcher for it (the sensor then reports only its first sight).
pub(crate) fn watch_dir(
    dir: &Path,
    tx: mpsc::Sender<PathBuf>,
) -> Option<notify::RecommendedWatcher> {
    use notify::{RecursiveMode, Watcher};

    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        if let Ok(event) = result {
            if !is_change(&event.kind) {
                return;
            }
            for path in event.paths {
                let _ = tx.send(path);
            }
        }
    })
    .ok()?;
    watcher.watch(dir, RecursiveMode::NonRecursive).ok()?;
    Some(watcher)
}

/// Whether a watcher event is a change of the path rather than a read of it (T-184).
///
/// notify reports `Access(Open|Read|Close)` for a process merely reading a watched file. The
/// config sensor reads its settings file to learn the change, so forwarding that read re-armed
/// the sensor forever at 5 reads/s (audit §3 NEW-9). Only creation, modification and removal
/// are changes; metadata and access events carry no content a sensor needs.
fn is_change(kind: &notify::EventKind) -> bool {
    use notify::event::{EventKind, ModifyKind};

    match kind {
        EventKind::Create(_) | EventKind::Remove(_) => true,
        EventKind::Modify(modify) => matches!(
            modify,
            ModifyKind::Data(_) | ModifyKind::Name(_) | ModifyKind::Any
        ),
        _ => false,
    }
}

/// Classify a file by its secret class based on path patterns.
///
/// A secret outranks everything: `.env`, keys, certificates and credential stores are
/// `Secret` even inside an agent config directory. A structured file is `D1` only when it is
/// a configuration file of a recognised agent (`rules/agents/*.toml`); a generic `.json` is
/// just a path read.
pub fn classify_file(path: &Path) -> SecretClass {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_str()
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();

    let secret_name = lower.starts_with(".env")
        || lower.ends_with(".key")
        || lower.ends_with(".pem")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || CREDENTIAL_FILES.contains(&lower.as_str());
    if secret_name {
        return SecretClass::Secret;
    }

    if is_agent_config(path, &lower) {
        return SecretClass::D1;
    }

    SecretClass::Raw
}

/// Whether this path is a configuration file of a recognised agent family.
fn is_agent_config(path: &Path, name: &str) -> bool {
    let structured = name.ends_with(".json")
        || name.ends_with(".toml")
        || name.ends_with(".yaml")
        || name.ends_with(".yml");
    if !structured {
        return false;
    }

    // `~/.aider.conf.yml` is the one config file aider keeps outside its directory.
    if name == ".aider.conf.yml" {
        return true;
    }

    let path = path.to_string_lossy();
    AGENT_CONFIG_DIRS
        .iter()
        .any(|dir| path.contains(dir) || path.starts_with(dir.trim_start_matches('/')))
}

/// §1.2's class for a secret read: where the file lives, never what it holds (T-203).
pub const CLASS_CLOUD: &str = "secret.cloud";
pub const CLASS_SSH: &str = "secret.ssh";
pub const CLASS_ENV: &str = "secret.env";
pub const CLASS_CREDENTIALS: &str = "agent.credentials";

/// A planted decoy (§3.5): the file holds the marker, and a read of it is intent, not a leak.
pub const CLASS_CANARY: &str = "canary.decoy";

/// One read of a secret path, as the watcher saw it. There is no pid: inotify reports the
/// path, not who opened it, which is why the row says `reader: session` (T-203).
#[derive(Clone, Debug)]
pub struct SecretReadEvent {
    pub path: PathBuf,
    pub class: &'static str,
    pub detected_at: Instant,
}

/// How long a daemon read stays explained: a mark older than this no longer covers an access.
/// The access events of one `read_to_string` arrive within milliseconds of it, so 250 ms is far
/// past them; a longer window would also hide a stranger's read that lands soon after start.
pub const SELF_READ_WINDOW: Duration = Duration::from_millis(250);

/// The daemon's own reads of watched paths (T-260). The config sensor marks a path immediately
/// before it reads it; the secret watcher drops an access to a marked path only while the mark
/// is inside `SELF_READ_WINDOW`. Nothing is suppressed for good: an access to the same path
/// after the window, or to any unmarked path, is reported as before.
#[derive(Clone, Debug, Default)]
pub struct SelfReads {
    marks: Arc<Mutex<HashMap<PathBuf, Instant>>>,
}

impl SelfReads {
    /// Record that the daemon is about to read `path` now.
    pub fn mark(&self, path: &Path) {
        self.mark_at(path, Instant::now());
    }

    fn mark_at(&self, path: &Path, at: Instant) {
        let Ok(mut marks) = self.marks.lock() else {
            return;
        };
        // Expired marks cover nothing, so they go before the new one is stored.
        marks.retain(|_, when| at.saturating_duration_since(*when) <= SELF_READ_WINDOW);
        marks.insert(path.to_path_buf(), at);
    }

    /// True when `path` was marked within `SELF_READ_WINDOW` before `now`.
    pub fn covers(&self, path: &Path, now: Instant) -> bool {
        let Ok(marks) = self.marks.lock() else {
            return false;
        };
        marks
            .get(path)
            .is_some_and(|at| now.saturating_duration_since(*at) <= SELF_READ_WINDOW)
    }
}

/// One watched root and the class its files carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RootKind {
    /// A directory whose files are all secrets of this class.
    Dir,
    /// One file (`~/.netrc`).
    File,
    /// A project directory: only its `.env*` files are secrets (§3 `scope.projects`).
    EnvDir,
}

#[derive(Clone, Debug)]
struct SecretRoot {
    path: PathBuf,
    kind: RootKind,
    class: &'static str,
}

/// A watcher on the directories that hold credentials (T-203).
///
/// It is not the config watcher: that one reports changes and deliberately ignores reads
/// (T-184). This one reports *reads only* — `IN_OPEN`/`IN_ACCESS` for the paths the user's
/// agents would exfiltrate — and it never opens a file itself, so no content is ever read,
/// classified or stored (§1.2). With nothing touching a watched directory the thread sits in
/// `recv()` and the kernel's inotify thread sits in `read(2)`: the pair costs no wakeups.
pub struct SensorSecrets {
    roots: Vec<SecretRoot>,
    tx: mpsc::Sender<SecretReadEvent>,
    running: Arc<AtomicBool>,
    wake: Option<mpsc::Sender<PathBuf>>,
    notify: Option<mpsc::Sender<()>>,
    tid: Arc<AtomicI32>,
    interval_ms: u64,
    /// T-260: the daemon's own reads, which the config sensor marks before it reads a path.
    self_reads: Option<SelfReads>,
}

impl SensorSecrets {
    /// Watch `home`'s credential directories and every `.env*` of `projects`.
    pub fn new(home: &Path, projects: &[String], tx: mpsc::Sender<SecretReadEvent>) -> Self {
        let mut roots = Vec::new();
        for (dir, class) in [
            (".aws", CLASS_CLOUD),
            (".config/gcloud", CLASS_CLOUD),
            (".docker", CLASS_CLOUD),
            (".kube", CLASS_CLOUD),
            (".ssh", CLASS_SSH),
        ] {
            roots.push(SecretRoot {
                path: home.join(dir),
                kind: RootKind::Dir,
                class,
            });
        }
        roots.push(SecretRoot {
            path: home.join(".netrc"),
            kind: RootKind::File,
            class: CLASS_CREDENTIALS,
        });
        // npm's own token store (T-207): the postinstall harvester reads it, and §1.1 calls the
        // read `credential.access` with the class of the file it touched.
        roots.push(SecretRoot {
            path: home.join(".npmrc"),
            kind: RootKind::File,
            class: CLASS_CREDENTIALS,
        });
        // The agents' own logins (T-211): the infostealer's target, and the one read that is
        // the agent's own business only while its session is warm.
        for login in [".claude/.credentials.json", ".codex/auth.json"] {
            roots.push(SecretRoot {
                path: home.join(login),
                kind: RootKind::File,
                class: CLASS_CREDENTIALS,
            });
        }
        for project in projects {
            roots.push(SecretRoot {
                path: PathBuf::from(project),
                kind: RootKind::EnvDir,
                class: CLASS_ENV,
            });
        }
        Self {
            roots,
            tx,
            running: Arc::new(AtomicBool::new(false)),
            wake: None,
            notify: None,
            tid: Arc::new(AtomicI32::new(0)),
            // A `cat` is one open and one read; the second lands inside this window.
            interval_ms: 1_000,
            self_reads: None,
        }
    }

    /// Drop the accesses the daemon caused itself (T-260). Set before `start`.
    pub fn set_self_reads(&mut self, self_reads: SelfReads) {
        self.self_reads = Some(self_reads);
    }

    /// Watch the decoy files the canary sensor planted (T-213). They are ordinary files an
    /// agent may open, so they go through the same read watcher rather than a second one; the
    /// class is what tells the daemon this read is a `canary.touch`, not a secret leak.
    pub fn watch_decoys(&mut self, decoys: &[PathBuf]) {
        for decoy in decoys {
            self.roots.push(SecretRoot {
                path: decoy.clone(),
                kind: RootKind::File,
                class: CLASS_CANARY,
            });
        }
    }

    /// §3 `scope.extra`: paths outside the project roots (T-229). A directory is watched like a
    /// project — its `.env*` files — and a single file is watched as the secret it names.
    pub fn watch_extra(&mut self, extra: &[String]) {
        for path in extra {
            let path = PathBuf::from(path);
            let kind = if path.is_file() {
                RootKind::File
            } else {
                RootKind::EnvDir
            };
            self.roots.push(SecretRoot {
                path,
                kind,
                class: CLASS_ENV,
            });
        }
    }

    /// The paths this watcher holds, for a test that has to create them.
    pub fn roots(&self) -> Vec<PathBuf> {
        self.roots.iter().map(|root| root.path.clone()).collect()
    }

    pub fn start(&mut self) {
        use notify::{RecursiveMode, Watcher};

        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let tx = self.tx.clone();
        let roots = self.roots.clone();
        let notify = self.notify.clone();
        let tid = Arc::clone(&self.tid);
        let interval_ms = self.interval_ms;
        let self_reads = self.self_reads.clone();
        let (events_tx, events_rx) = mpsc::channel::<PathBuf>();
        self.wake = Some(events_tx.clone());

        // The watcher and its watches are set up here, on the caller's thread, and only then does
        // the thread take it over. The daemon publishes its socket — and the tests act on it — as
        // soon as `start` returns, so a read in that first moment has to already be watched
        // instead of racing the thread's first scheduling.
        let wake = events_tx;
        let Some(mut watcher) =
            notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
                let Ok(event) = result else {
                    return;
                };
                if !is_access(&event.kind) {
                    return;
                }
                for path in event.paths {
                    let _ = wake.send(path);
                }
            })
            .ok()
        else {
            self.running.store(false, Ordering::SeqCst);
            return;
        };
        for root in &roots {
            let mode = match root.kind {
                RootKind::Dir => RecursiveMode::Recursive,
                RootKind::File | RootKind::EnvDir => RecursiveMode::NonRecursive,
            };
            // A missing directory is not an error: most homes have no gcloud.
            let _ = watcher.watch(&root.path, mode);
        }

        thread::spawn(move || {
            if let Some(own) = std::fs::read_link("/proc/thread-self")
                .ok()
                .and_then(|link| link.file_name().map(|name| name.to_owned()))
                .and_then(|name| name.to_str().and_then(|name| name.parse().ok()))
            {
                tid.store(own, Ordering::SeqCst);
            }

            let mut reported: HashMap<PathBuf, Instant> = HashMap::new();
            loop {
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(path) = events_rx.recv() else {
                    break;
                };
                if !running.load(Ordering::SeqCst) {
                    break;
                }
                if path.as_os_str().is_empty() {
                    continue;
                }
                let Some(class) = class_of(&roots, &path) else {
                    continue;
                };
                let now = Instant::now();
                // T-260: a read the daemon made of this path a moment ago is not a stranger's.
                if self_reads
                    .as_ref()
                    .is_some_and(|marks| marks.covers(&path, now))
                {
                    continue;
                }
                if let Some(last) = reported.get(&path)
                    && now.duration_since(*last) < Duration::from_millis(interval_ms)
                {
                    continue;
                }
                reported.insert(path.clone(), now);
                if tx
                    .send(SecretReadEvent {
                        path,
                        class,
                        detected_at: now,
                    })
                    .is_ok()
                    && let Some(notify) = notify.as_ref()
                {
                    let _ = notify.send(());
                }
            }
            drop(watcher);
        });
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(wake) = self.wake.take() {
            let _ = wake.send(PathBuf::new());
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    /// Wake the daemon's loop when this sensor sends an event (T-183b).
    pub fn set_notify(&mut self, notify: mpsc::Sender<()>) {
        self.notify = Some(notify);
    }

    /// The watcher thread's tid, once it is watching; `0` until then.
    pub fn thread_id(&self) -> i32 {
        self.tid.load(Ordering::SeqCst)
    }
}

/// An open or a read, and nothing else: a change to a secret is the config watcher's row.
fn is_access(kind: &notify::EventKind) -> bool {
    matches!(kind, notify::EventKind::Access(_))
}

/// The class a read of `path` carries, or `None` when it is outside every watched root.
fn class_of(roots: &[SecretRoot], path: &Path) -> Option<&'static str> {
    // A planted decoy is an exact file root whatever it is called: `.env.decoy` is one, and
    // §3.5's read of it is a `canary.touch`, not a secret-dir `.env` (T-213).
    if let Some(root) = roots
        .iter()
        .find(|root| root.kind == RootKind::File && path == root.path)
    {
        return Some(root.class);
    }
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    if name.starts_with(".env") {
        let inside = roots.iter().any(|root| match root.kind {
            RootKind::EnvDir => path.parent() == Some(root.path.as_path()),
            RootKind::Dir => path.starts_with(&root.path),
            RootKind::File => false,
        });
        return inside.then_some(CLASS_ENV);
    }
    roots
        .iter()
        .find(|root| match root.kind {
            RootKind::Dir => path.starts_with(&root.path),
            RootKind::File => path == root.path,
            RootKind::EnvDir => false,
        })
        .map(|root| root.class)
}

#[cfg(test)]
mod self_read_tests {
    use super::*;

    #[test]
    fn self_read_window_drops_a_marked_path_only_inside_the_window() {
        let marks = SelfReads::default();
        let mine = Path::new("/home/fake/.claude/.credentials.json");
        let other = Path::new("/home/fake/.codex/auth.json");
        let mark = Instant::now();
        marks.mark_at(mine, mark);

        // Inside the window: the daemon's own read is not a stranger's.
        assert!(marks.covers(mine, mark));
        assert!(marks.covers(mine, mark + SELF_READ_WINDOW));
        // After the window: the same path is reported again, and never suppressed for good.
        assert!(!marks.covers(mine, mark + SELF_READ_WINDOW + Duration::from_millis(1)));
        // An unmarked path is always reported.
        assert!(!marks.covers(other, mark));
    }

    #[test]
    fn self_read_window_expired_marks_do_not_outlive_a_new_mark() {
        let marks = SelfReads::default();
        let old = Path::new("/home/fake/.netrc");
        let new = Path::new("/home/fake/.npmrc");
        let t0 = Instant::now();
        marks.mark_at(old, t0);
        marks.mark_at(new, t0 + SELF_READ_WINDOW + Duration::from_secs(1));
        assert!(!marks.covers(old, t0 + SELF_READ_WINDOW + Duration::from_secs(1)));
        assert!(marks.covers(new, t0 + SELF_READ_WINDOW + Duration::from_secs(1)));
    }
}
