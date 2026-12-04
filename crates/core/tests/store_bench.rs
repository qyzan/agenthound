//! Spike T-093: sustained insert rate + p99 latency for a single writer + WAL +
//! per-row `prev` hash chain, at 1k/5k/20k events/s bursts.
//!
//! Throwaway harness. Run with:
//!   cargo test -p core --test store_bench -- --ignored --nocapture

use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use agenthound_core::event::{Chain, Event, EventKind, Fidelity, Sensor};
use rusqlite::Connection;

const BURSTS: [usize; 3] = [1_000, 5_000, 20_000];

struct Row {
    n: usize,
    total: Duration,
    p50: f64,
    p99: f64,
    p999: f64,
}

fn bench(n: usize) -> Row {
    // Cargo's temp dir under `target/`: the same real disk as the data home, no user path in the
    // fixture, and the files are removed at the end of the run.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("store-bench");
    fs::create_dir_all(&dir).expect("bench dir");
    let db_path = dir.join(format!("bench-{n}.db"));
    // Clean any leftover from a previous run.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(format!("{}{}", db_path.display(), suffix));
    }

    let conn = Connection::open(&db_path).expect("open db");
    conn.execute_batch("PRAGMA journal_mode=WAL;").expect("wal");
    conn.execute_batch("PRAGMA synchronous=NORMAL;")
        .expect("sync");
    conn.execute_batch(
        "CREATE TABLE events (\
            id TEXT PRIMARY KEY,\
            prev TEXT,\
            mono INTEGER NOT NULL,\
            ts TEXT NOT NULL,\
            payload TEXT NOT NULL\
         );",
    )
    .expect("create table");

    let mut chain = Chain::new();
    let mut durations: Vec<Duration> = Vec::with_capacity(n);
    let ts = "2026-12-02T00:00:00.000Z";

    let wall_start = Instant::now();
    for i in 0..n {
        let ev_start = Instant::now();
        let event = Event::new(
            EventKind::FileRead,
            Sensor::File,
            Fidelity::High,
            ts,
            i as u64,
        );
        let sealed = chain.seal(event).expect("seal");
        let payload = agenthound_core::event::canonical(&sealed, true).expect("canonical");
        let id = sealed.id.as_ref().unwrap().as_str().to_string();
        let prev = sealed.prev.as_ref().map(|e| e.as_str().to_string());
        conn.execute(
            "INSERT INTO events (id, prev, mono, ts, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
            (id.as_str(), prev.as_deref(), i as i64, ts, payload.as_str()),
        )
        .expect("insert");
        durations.push(ev_start.elapsed());
    }
    let total = wall_start.elapsed();

    // Cleanup.
    drop(conn);
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = fs::remove_file(format!("{}{}", db_path.display(), suffix));
    }

    durations.sort();
    let pct = |p: f64| -> f64 {
        let idx = ((p * durations.len() as f64).ceil() as usize).saturating_sub(1);
        let idx = idx.min(durations.len() - 1);
        durations[idx].as_secs_f64() * 1000.0
    };

    Row {
        n,
        total,
        p50: pct(0.50),
        p99: pct(0.99),
        p999: pct(0.999),
    }
}

#[test]
#[ignore]
fn store_bench() {
    println!();
    println!("T-093: SQLite WAL + per-row hash chain (autocommit, synchronous=NORMAL)");
    println!(
        "{:>8} {:>10} {:>12} {:>10} {:>10} {:>10}",
        "events", "total_ms", "events/s", "p50_ms", "p99_ms", "p99.9_ms"
    );
    println!("{}", "-".repeat(72));

    let mut rows = Vec::new();
    for &n in &BURSTS {
        let r = bench(n);
        let eps = r.n as f64 / r.total.as_secs_f64();
        println!(
            "{:>8} {:>10.1} {:>12.0} {:>10.3} {:>10.3} {:>10.3}",
            r.n,
            r.total.as_secs_f64() * 1000.0,
            eps,
            r.p50,
            r.p99,
            r.p999
        );
        rows.push((r, eps));
    }

    // Kill criterion from backlog T-093: < 2k events/s sustained, or p99 > 50 ms at peak.
    // We treat the largest burst as the peak and require its p99 < 50 ms.
    // Sustained rate: require at least one burst (the 5k one) to reach 2k events/s.
    let peak = &rows[rows.len() - 1].0;
    let sustained_eps = rows[1].1; // 5k burst as "sustained-ish"
    assert!(peak.p99 < 50.0, "peak p99 {:.3} ms exceeds 50 ms", peak.p99);
    assert!(
        sustained_eps >= 2000.0,
        "sustained rate {:.0} events/s below 2k",
        sustained_eps
    );
}
