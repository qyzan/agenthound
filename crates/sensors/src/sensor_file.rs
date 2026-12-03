use std::collections::HashSet;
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

/// A sensor that watches a directory for file changes.
pub struct SensorFile {
    path: PathBuf,
    interval_ms: u64,
    watched: HashSet<PathBuf>,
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
            watched: HashSet::new(),
            tx,
            running: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn start(&mut self) {
        self.running.store(true, Ordering::SeqCst);
        let running = self.running.clone();
        let tx = self.tx.clone();
        let path = self.path.clone();
        let interval_ms = self.interval_ms;
        let watched: HashSet<PathBuf> = self.watched.clone();

        thread::spawn(move || {
            let mut debounce = PathDebounce::new(interval_ms);
            let scan_interval = Duration::from_millis(100);

            while running.load(Ordering::SeqCst) {
                let mut new_files = Vec::new();

                if let Ok(entries) = std::fs::read_dir(&path) {
                    for entry in entries.flatten() {
                        let entry_path = entry.path();

                        if watched.contains(&entry_path) {
                            continue;
                        }

                        if entry.file_type().map_or(true, |ft| !ft.is_file()) {
                            continue;
                        }

                        new_files.push(entry_path);
                    }
                }

                for file_path in &new_files {
                    if debounce.should_report() {
                        let secret_class = classify_file(file_path);

                        let event = FileEvent {
                            path: file_path.clone(),
                            secret_class,
                            detected_at: Instant::now(),
                        };

                        let _ = tx.send(event);
                    }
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
