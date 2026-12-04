//! T-015: warm scan < 300 ms, restart < 400 ms on the fake corpus.
//!
//! Verify: `cargo test -p inventory --test budget -- --nocapture`
//!
//! The corpus is the six fake homes from T-014 merged into one directory, copied to a
//! temporary root so the scan state and the checkpoint DB land there instead of in the
//! developer's home: the checkpoint DB is opened inside the home being scanned, so no
//! `HOME` override is needed (T-105).
//!
//! Budgets: `ARCHITECTURE.md` §6.2/§6.9 (restart ≈ 300 ms; T-015 card: warm < 300 ms,
//! restart < 400 ms).

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use inventory::{Install, ScanMode, init_pool, load_latest_checkpoint, orchestrate, scan_home};

const WARM_BUDGET: Duration = Duration::from_millis(300);
const RESTART_BUDGET: Duration = Duration::from_millis(400);
const WARM_RUNS: usize = 5;

fn fixtures_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/homes")
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let source = entry.path();
        let target = to.join(entry.file_name());
        if source.is_dir() {
            copy_dir(&source, &target);
        } else {
            fs::copy(&source, &target).unwrap();
        }
    }
}

/// Merge every fake home into `corpus` (one home that contains all families).
fn build_corpus(corpus: &Path) {
    fs::create_dir_all(corpus).unwrap();
    for entry in fs::read_dir(fixtures_root()).unwrap().flatten() {
        if entry.path().is_dir() {
            copy_dir(&entry.path(), corpus);
        }
    }
}

fn temp_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "agenthound-budget-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

fn median(samples: &mut [Duration]) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

#[test]
fn scan_budget_on_the_fake_corpus() {
    let root = temp_root();
    let corpus = root.join("corpus");
    build_corpus(&corpus);

    // COLD: first ever scan, builds state and persists it.
    let cold_start = Instant::now();
    let (cold_installs, cold_state) = orchestrate(&corpus, false, true, false).unwrap();
    let cold = cold_start.elapsed();
    assert!(
        cold_state.last_cold.is_some(),
        "a cold scan must record last_cold"
    );

    // WARM: repeated scans over the same corpus (OS cache warm).
    let mut warm_samples: Vec<Duration> = Vec::with_capacity(WARM_RUNS);
    for _ in 0..WARM_RUNS {
        let start = Instant::now();
        let installs = scan_home(&corpus);
        warm_samples.push(start.elapsed());
        assert_eq!(
            installs.len(),
            cold_installs.len(),
            "a warm scan must see the same corpus as the cold scan"
        );
    }
    let warm_median = median(&mut warm_samples.clone());
    let warm_max = *warm_samples.iter().max().unwrap();

    // RESTART: state persisted by the cold scan, then the resume path re-scans and
    // reconciles through the checkpoint DB.
    let restart_start = Instant::now();
    let (restart_installs, restart_state) = orchestrate(&corpus, false, false, true).unwrap();
    let restart = restart_start.elapsed();

    println!("corpus_installs={}", cold_installs.len());
    println!("cold               = {cold:>10.2?}");
    println!("warm median        = {warm_median:>10.2?} ({WARM_RUNS} runs)");
    println!("warm max           = {warm_max:>10.2?}");
    println!("restart (resume)   = {restart:>10.2?}");
    println!("budget             = warm < {WARM_BUDGET:.0?}, restart < {RESTART_BUDGET:.0?}");

    // `resume` returns only paths whose fingerprint changed since the cold scan, so an
    // untouched corpus correctly reports nothing. Prove the path still works by touching
    // one artifact and expecting exactly that path back.
    let touched = corpus.join(".cargo/bin/codex");
    fs::write(
        &touched,
        "#!/bin/sh\n# changed for the resume assertion\nexit 42\n",
    )
    .unwrap();
    let (changed_installs, _) = orchestrate(&corpus, false, false, true).unwrap();
    let saw_touched = changed_installs
        .iter()
        .any(|install| install.path == touched);

    println!(
        "restart unchanged -> {} entries; after touching codex -> {} entries (saw_touched={saw_touched})",
        restart_installs.len(),
        changed_installs.len()
    );

    assert!(
        restart_installs.is_empty(),
        "resume must not re-report artifacts whose fingerprints did not change"
    );
    assert!(
        saw_touched,
        "a changed artifact must be reported by the resume path"
    );
    assert_eq!(
        changed_installs.len(),
        1,
        "a restart must report only the changed artifact, not the whole corpus"
    );
    assert!(
        restart_state.last_cold.is_some(),
        "the resumed state must not lose the cold-scan marker"
    );
    assert!(
        warm_max < WARM_BUDGET,
        "warm scan max {warm_max:.2?} exceeds the {WARM_BUDGET:.0?} budget"
    );
    assert!(
        restart < RESTART_BUDGET,
        "restart {restart:.2?} exceeds the {RESTART_BUDGET:.0?} budget"
    );

    let _ = fs::remove_dir_all(&root);
}

/// One home holding a single agent binary: `<root>/<name>/.cargo/bin/<binary>`.
fn small_home(root: &Path, name: &str, binary: &str) -> PathBuf {
    let home = root.join(name);
    fs::create_dir_all(home.join(".cargo/bin")).unwrap();
    fs::write(home.join(".cargo/bin").join(binary), b"#!/bin/sh\n").unwrap();
    home
}

fn checkpoint_path(home: &Path) -> PathBuf {
    home.join(".inventory_scan_checkpoints.db")
}

/// `scan_home` also walks fixed system directories, so on a host with an agent installed in
/// `/usr/bin` the absolute counts include it. Every assertion below is about the home under
/// test, so the system entries are filtered out here.
fn home_only(installs: Vec<Install>, home: &Path) -> Vec<Install> {
    installs
        .into_iter()
        .filter(|install| install.path.starts_with(home))
        .collect()
}

/// Positive: two homes get two checkpoints, each holding only its own paths.
#[test]
fn each_home_owns_its_checkpoint() {
    let root = temp_root();
    let home_a = small_home(&root, "home-a", "claude");
    let home_b = small_home(&root, "home-b", "codex");

    let (a_installs, _) = orchestrate(&home_a, false, true, false).unwrap();
    let (b_installs, _) = orchestrate(&home_b, false, true, false).unwrap();
    let a_installs = home_only(a_installs, &home_a);
    let b_installs = home_only(b_installs, &home_b);
    assert_eq!(a_installs.len(), 1, "{a_installs:?}");
    assert_eq!(b_installs.len(), 1, "{b_installs:?}");

    assert!(
        checkpoint_path(&home_a).exists(),
        "A's checkpoint DB must live inside A"
    );
    assert!(
        checkpoint_path(&home_b).exists(),
        "B's checkpoint DB must live inside B"
    );

    let mut pool_a = init_pool(&home_a).unwrap();
    let state_a = load_latest_checkpoint(&mut pool_a, &home_a, ScanMode::Resume)
        .unwrap()
        .expect("A must have persisted a checkpoint");
    let mut pool_b = init_pool(&home_b).unwrap();
    let state_b = load_latest_checkpoint(&mut pool_b, &home_b, ScanMode::Resume)
        .unwrap()
        .expect("B must have persisted a checkpoint");

    assert!(
        state_a
            .fingerprints
            .contains_key(&home_a.join(".cargo/bin/claude")),
        "A's checkpoint holds A's artifact: {:?}",
        state_a.fingerprints.keys().collect::<Vec<_>>()
    );
    assert!(
        state_b
            .fingerprints
            .contains_key(&home_b.join(".cargo/bin/codex")),
        "B's checkpoint holds B's artifact: {:?}",
        state_b.fingerprints.keys().collect::<Vec<_>>()
    );
    assert!(
        !state_a
            .fingerprints
            .keys()
            .any(|path| path.starts_with(&home_b)),
        "A's checkpoint must not contain B's paths"
    );
    assert!(
        !state_b
            .fingerprints
            .keys()
            .any(|path| path.starts_with(&home_a)),
        "B's checkpoint must not contain A's paths"
    );

    // Scanning B did not disturb A: a resume of A still finds nothing changed.
    let (resume_a, _) = orchestrate(&home_a, false, false, true).unwrap();
    let resume_a = home_only(resume_a, &home_a);
    assert!(
        resume_a.is_empty(),
        "A's resume must not re-report unchanged artifacts: {resume_a:?}"
    );

    let _ = fs::remove_dir_all(&root);
}

/// Positive: a same-length rewrite inside the same second is still a change (T-106).
#[test]
fn same_size_rewrite_within_one_second_is_detected() {
    let root = temp_root();
    let home = small_home(&root, "home", "codex");
    let artifact = home.join(".cargo/bin/codex");
    fs::write(&artifact, b"#!/bin/sh\nexit 0\n").unwrap();

    let (cold, _) = orchestrate(&home, false, true, false).unwrap();
    let cold = home_only(cold, &home);
    assert_eq!(cold.len(), 1, "{cold:?}");

    let before = fs::metadata(&artifact).unwrap();

    // Same length, different bytes, then the exact original mtime is put back, so the
    // seconds of mtime, the size and the inode all still match: only the nanosecond part of
    // mtime and the ctime can reveal this write.
    fs::write(&artifact, b"#!/bin/sh\nexit 1\n").unwrap();
    let file = fs::File::options().write(true).open(&artifact).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(before.modified().unwrap()))
        .unwrap();
    drop(file);

    let after = fs::metadata(&artifact).unwrap();
    assert_eq!(before.len(), after.len(), "the rewrite keeps the size");
    assert_eq!(
        (before.mtime(), before.mtime_nsec()),
        (after.mtime(), after.mtime_nsec()),
        "the fixture restores the exact mtime, so a seconds-only token sees no change"
    );
    assert_ne!(
        (before.ctime(), before.ctime_nsec()),
        (after.ctime(), after.ctime_nsec()),
        "the write bumps the ctime"
    );

    let (resume, _) = orchestrate(&home, false, false, true).unwrap();
    let resume = home_only(resume, &home);
    assert_eq!(
        resume.len(),
        1,
        "a same-length, same-second rewrite must be reported: {resume:?}"
    );
    assert_eq!(resume[0].path, artifact);

    let _ = fs::remove_dir_all(&root);
}

/// Negative: an artifact nobody touched is not reported as changed.
#[test]
fn untouched_artifacts_are_not_reported_as_changed() {
    let root = temp_root();
    let home = small_home(&root, "home", "claude");

    let (cold, _) = orchestrate(&home, false, true, false).unwrap();
    let cold = home_only(cold, &home);
    assert_eq!(cold.len(), 1, "{cold:?}");

    for run in 0..2 {
        let (resume, _) = orchestrate(&home, false, false, true).unwrap();
        let resume = home_only(resume, &home);
        assert!(
            resume.is_empty(),
            "resume {run} must not report an untouched artifact: {resume:?}"
        );
    }

    let _ = fs::remove_dir_all(&root);
}

/// Negative: scanning B never reads A's state, even though A was scanned first.
#[test]
fn scanning_one_home_does_not_read_anothers_state() {
    let root = temp_root();
    let home_a = small_home(&root, "home-a", "claude");
    let home_b = small_home(&root, "home-b", "codex");

    orchestrate(&home_a, false, true, false).unwrap();

    // B has never been scanned, so its own pool has nothing for it.
    let mut pool_b = init_pool(&home_b).unwrap();
    assert!(
        load_latest_checkpoint(&mut pool_b, &home_b, ScanMode::Resume)
            .unwrap()
            .is_none(),
        "B must not inherit A's checkpoint"
    );

    // A resume over the fresh home B therefore reports B's artifacts as new, and never
    // mentions A's.
    let (b_installs, b_state) = orchestrate(&home_b, false, false, true).unwrap();
    let b_installs = home_only(b_installs, &home_b);
    assert_eq!(
        b_installs.len(),
        1,
        "a resume over a never-scanned home reports its artifacts: {b_installs:?}"
    );
    assert_eq!(b_installs[0].path, home_b.join(".cargo/bin/codex"));
    // B's checkpoint holds B's artifacts plus the machine's fixed system directories —
    // never anything under A.
    assert!(
        b_state
            .fingerprints
            .contains_key(&home_b.join(".cargo/bin/codex")),
        "B's checkpoint holds B's artifact"
    );
    assert!(
        !b_state
            .fingerprints
            .keys()
            .any(|path| path.starts_with(&home_a)),
        "B's checkpoint must not contain A's paths"
    );
    assert!(
        !b_state
            .fingerprints
            .contains_key(&home_a.join(".cargo/bin/claude"))
    );

    // B's store holds nothing of A's, and A's holds nothing of B's: a single shared DB
    // would answer either query with the other home's checkpoint.
    assert!(
        load_latest_checkpoint(&mut pool_b, &home_a, ScanMode::Resume)
            .unwrap()
            .is_none(),
        "A's state must not be readable from B's store"
    );

    // ... and A's checkpoint is untouched.
    let mut pool_a = init_pool(&home_a).unwrap();
    assert!(
        load_latest_checkpoint(&mut pool_a, &home_b, ScanMode::Resume)
            .unwrap()
            .is_none(),
        "B's state must not be readable from A's store"
    );
    let state_a = load_latest_checkpoint(&mut pool_a, &home_a, ScanMode::Resume)
        .unwrap()
        .expect("A must keep its checkpoint");
    assert!(
        state_a
            .fingerprints
            .contains_key(&home_a.join(".cargo/bin/claude"))
    );
    assert!(
        !state_a
            .fingerprints
            .keys()
            .any(|path| path.starts_with(&home_b))
    );

    let _ = fs::remove_dir_all(&root);
}
