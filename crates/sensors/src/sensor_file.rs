use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// Secret classification, matching the inventory retention classes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretClass {
    Raw,
    D1,
    D2,
    Incident,
    Unknown,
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

        thread::spawn(move || {
            let mut watched: HashMap<PathBuf, Watched> = HashMap::new();
            let scan_interval = Duration::from_millis(100);

            while running.load(Ordering::SeqCst) {
                let mut changed: Vec<(PathBuf, Stamp)> = Vec::new();

                if let Ok(entries) = std::fs::read_dir(&path) {
                    for entry in entries.flatten() {
                        if entry.file_type().map_or(true, |ft| !ft.is_file()) {
                            continue;
                        }
                        let entry_path = entry.path();
                        let Some(current) = stamp(&entry_path) else {
                            continue;
                        };

                        match watched.get_mut(&entry_path) {
                            None => changed.push((entry_path, current)),
                            Some(known) if known.stamp != current => {
                                // Fold the write into this window either way: a suppressed
                                // change must not be reported later as a fresh one.
                                known.stamp = current;
                                if known.debounce.should_report() {
                                    let secret_class = classify_file(&entry_path);
                                    let event = FileEvent {
                                        path: entry_path.clone(),
                                        secret_class,
                                        detected_at: Instant::now(),
                                    };
                                    let _ = tx.send(event);
                                }
                            }
                            Some(_) => {}
                        }
                    }
                }

                // First sight: record the watch and report once, then stay quiet until the
                // stamp changes. This is what stops the same path being reported every tick.
                for (file_path, current) in changed {
                    let secret_class = classify_file(&file_path);
                    let event = FileEvent {
                        path: file_path.clone(),
                        secret_class,
                        detected_at: Instant::now(),
                    };
                    let _ = tx.send(event);
                    // Stamp the debounce window at this event: a fresh `PathDebounce` starts
                    // its clock one interval in the past, which would let the very next change
                    // through instead of folding it into this event.
                    let mut debounce = PathDebounce::new(interval_ms);
                    debounce.should_report();
                    watched.insert(
                        file_path,
                        Watched {
                            stamp: current,
                            debounce,
                        },
                    );
                }

                thread::sleep(scan_interval);
            }
        });
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

/// Classify a file by its secret class based on path patterns.
pub fn classify_file(path: &Path) -> SecretClass {
    let name = path.file_name().unwrap_or_default().to_str().unwrap_or("");

    if name.starts_with(".env") || name.ends_with(".key") || name.ends_with(".pem") {
        return SecretClass::Raw;
    }

    if path.to_str().unwrap_or("").contains("/config/")
        || name.ends_with(".json")
        || name.ends_with(".toml")
        || name.ends_with(".yaml")
        || name.ends_with(".yml")
    {
        return SecretClass::D1;
    }

    SecretClass::Incident
}
