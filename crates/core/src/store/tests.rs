use super::*;

fn ev(mono: u64) -> Event {
    Event::new(
        EventKind::FileRead,
        Sensor::File,
        Fidelity::Medium,
        "2026-12-02T09:15:00.000Z",
        mono,
    )
}

#[test]
fn store_append_and_read_roundtrip() {
    let dir = std::env::temp_dir().join("agenthound-store-test-rt");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open(&path).unwrap();
    let e = ev(1);
    let id = store.append(&e).unwrap();
    assert_eq!(store.count().unwrap(), 1);
    let all = store.read_all().unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id.as_ref().unwrap(), &id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_redaction_aborts_on_secret() {
    let dir = std::env::temp_dir().join("agenthound-store-test-red");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open_with_secrets(&path, vec!["supersecret".to_string()]).unwrap();
    let mut e = ev(2);
    e.path = Some("supersecret".to_string());
    let res = store.append(&e);
    assert!(res.is_err());
    assert_eq!(store.count().unwrap(), 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_chain_tamper_detected() {
    let dir = std::env::temp_dir().join("agenthound-store-test-tamper");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open(&path).unwrap();
    store.append(&ev(1)).unwrap();
    store.append(&ev(2)).unwrap();
    assert!(store.is_intact().unwrap());
    // tamper
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE events SET payload = REPLACE(payload, 'file.read', 'file.write') WHERE rowid = 2",
        [],
    )
    .unwrap();
    drop(conn);
    let store2 = Store::open(&path).unwrap();
    assert!(!store2.is_intact().unwrap());
    assert!(!store2.verify().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_accepts_first_event_without_prev() {
    let dir = std::env::temp_dir().join("agenthound-store-test-genesis");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let store = Store::open(&path).unwrap();
    let first = store.append(&ev(1)).unwrap();
    assert!(store.read_all().unwrap()[0].prev.is_none());

    // A restart whose last row *is* our genesis must still resume: `open` reads the head
    // back from the store, which is a different situation from a caller offering one.
    drop(store);
    let store = Store::open(&path).unwrap();
    let second = store.append(&ev(2)).unwrap();

    let all = store.read_all().unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id.as_ref(), Some(&first));
    assert!(all[0].prev.is_none(), "the first event is genesis");
    assert_eq!(all[1].id.as_ref(), Some(&second));
    assert_eq!(all[1].prev.as_ref(), Some(&first));
    assert!(store.is_intact().unwrap());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_rejects_sealed_event_without_prev() {
    let dir = std::env::temp_dir().join("agenthound-store-test-forged-head");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let store = Store::open(&path).unwrap();
    let first = store.append(&ev(1)).unwrap();
    let second = store.append(&ev(2)).unwrap();

    // A sealed genesis-shaped event from outside this writer: adopting it would make it
    // the head and let the caller bolt any history onto our chain.
    let mut foreign = Chain::new();
    let forged = foreign.seal(ev(50)).unwrap();
    assert!(forged.id.is_some() && forged.prev.is_none());

    let error = store
        .append(&forged)
        .expect_err("a sealed event without prev must not be adopted as head");
    assert!(matches!(
        error,
        StoreError::Chain(ChainError::SealedWithoutPrev)
    ));
    assert!(error.to_string().contains("chain head"), "{error}");

    assert_eq!(store.count().unwrap(), 2, "nothing was stored");
    let next = store.append(&ev(3)).unwrap();
    let all = store.read_all().unwrap();
    assert_eq!(
        all[0].id.as_ref(),
        Some(&first),
        "the head was not replaced"
    );
    assert_eq!(all.len(), 3);
    assert_eq!(all[1].id.as_ref(), Some(&second));
    assert_eq!(
        all[2].prev.as_ref(),
        Some(&second),
        "the head is still our event, not the forged one"
    );
    assert_eq!(all[2].id.as_ref(), Some(&next));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_fifo_cap() {
    let dir = std::env::temp_dir().join("agenthound-store-test-fifo");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open_with_capacity(&path, 1).unwrap(); // tiny cap
    for i in 0..5 {
        let _ = store.append(&ev(10 + i));
    }
    // size should be <= cap or empty due to tiny cap
    assert!(store.footprint_bytes() <= 1 || store.count().unwrap() == 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_cap_counts_wal_footprint() {
    let dir = std::env::temp_dir().join("agenthound-store-test-fifo-footprint");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    // The main file alone stays near 4 KiB here; only the WAL carries the bulk.
    let cap = 256 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    let payload = "x".repeat(400);
    for i in 0..1_500u64 {
        let mut e = ev(i + 1);
        e.path = Some(payload.clone());
        store.append(&e).unwrap();
    }

    assert!(
        store.count().unwrap() < 1_500,
        "footprint cap evicted nothing: count={}",
        store.count().unwrap()
    );
    assert!(
        store.count().unwrap() > 0,
        "cap drained the whole store instead of evicting down to it"
    );
    assert!(
        store.footprint_bytes() <= cap,
        "footprint {} exceeds cap {cap} (main file {}, wal {})",
        store.footprint_bytes(),
        store.main_file_bytes(),
        store.footprint_bytes() - store.main_file_bytes()
    );
    // The checkpoint folded the WAL into the main file: it is no longer the 4 KiB
    // header it started as.
    assert!(store.main_file_bytes() > 4096);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_cap_evicts_raw_reads_before_incidents() {
    let dir = std::env::temp_dir().join("agenthound-store-test-fifo-class");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let cap = 256 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    let payload = "y".repeat(400);

    // The oldest row in the store, but the class that is retained longest: a plain
    // rowid FIFO would throw it away first.
    let mut tamper = Event::new(
        EventKind::LogTamper,
        Sensor::Storage,
        Fidelity::High,
        "2026-12-02T09:15:00.000Z",
        1,
    );
    tamper.path = Some(payload.clone());
    assert_eq!(Store::retention_class(&tamper), RetentionClass::Incident);
    store.append(&tamper).unwrap();

    for i in 0..1_500u64 {
        let mut e = ev(i + 2);
        e.path = Some(payload.clone());
        store.append(&e).unwrap();
    }

    let all = store.read_all().unwrap();
    assert!(all.len() < 1_501, "cap evicted nothing: {} rows", all.len());
    assert!(
        all.iter().any(|e| e.kind == EventKind::LogTamper),
        "eviction dropped the incident row before the raw reads"
    );
    assert!(store.footprint_bytes() <= cap);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_cap_keeps_rows_under_cap() {
    let dir = std::env::temp_dir().join("agenthound-store-test-fifo-under");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let cap = 8 * 1024 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    for i in 0..50u64 {
        store.append(&ev(i + 1)).unwrap();
    }

    assert_eq!(store.count().unwrap(), 50);
    assert!(store.footprint_bytes() <= cap);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_cap_evicts_a_row_bigger_than_the_budget() {
    let dir = std::env::temp_dir().join("agenthound-store-test-big-row");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    // 40 KiB in a 64 KiB cap: the oldest row alone exceeds the eviction budget
    // (footprint - cap + slack), so a batch selection finds nothing to delete.
    let cap = 64 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    let payload = "b".repeat(40 * 1024);
    for i in 0..8u64 {
        let mut e = ev(i + 1);
        e.path = Some(payload.clone());
        store
            .append(&e)
            .unwrap_or_else(|err| panic!("append {i} failed: {err}"));
        assert!(
            store.footprint_bytes() <= cap || store.count().unwrap() == 0,
            "append {i} left {} bytes over a {cap} cap with {} rows",
            store.footprint_bytes(),
            store.count().unwrap()
        );
    }
    // Still a working store afterwards, not a wedged one.
    store.append(&ev(99)).unwrap();
    assert!(store.count().unwrap() <= 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_cap_shrinks_a_bulk_overflow() {
    let dir = std::env::temp_dir().join("agenthound-store-test-fifo-bulk");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    // Nothing is over the cap until it is lowered, so a single enforcement has a large
    // deficit to shed: the shape a changed setting or a long unstructured run leaves.
    let store = Store::open(&path).unwrap();
    let payload = "z".repeat(300);
    let mut tamper = Event::new(
        EventKind::LogTamper,
        Sensor::Storage,
        Fidelity::High,
        "2026-12-02T09:15:00.000Z",
        1,
    );
    tamper.path = Some(payload.clone());
    store.append(&tamper).unwrap();
    for i in 0..300u64 {
        let mut e = ev(i + 2);
        e.path = Some(payload.clone());
        store.append(&e).unwrap();
    }
    assert_eq!(store.count().unwrap(), 301);

    let cap = 96 * 1024;
    store.set_max_bytes(cap);
    store.enforce_cap().unwrap();

    assert!(
        store.footprint_bytes() <= cap,
        "bulk overflow left {} bytes against a {cap} cap",
        store.footprint_bytes()
    );
    let all = store.read_all().unwrap();
    assert!(all.len() < 301, "nothing was evicted");
    assert!(
        all.iter().any(|e| e.kind == EventKind::LogTamper),
        "the incident row went before the raw reads"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_prune_removes_old() {
    let dir = std::env::temp_dir().join("agenthound-store-test-prune");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);
    let store = Store::open(&path).unwrap();
    let mut old = ev(1);
    old.ts = "2020-01-01T00:00:00.000Z".to_string();
    store.append(&old).unwrap();
    // RawFileRead retention is one day, so the fixture's fixed date would itself
    // age out. Anchor the event that must survive to "now".
    let mut fresh = ev(2);
    fresh.ts = now_rfc3339();
    store.append(&fresh).unwrap();
    let n = store.prune().unwrap();
    assert_eq!(n, 1);
    assert_eq!(store.count().unwrap(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_evict_reports_a_trim() {
    let dir = std::env::temp_dir().join("agenthound-store-test-evict-trim");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    // Two classes, interleaved: the cap sheds the raw reads first and leaves holes in
    // the middle of the chain, where the survivors are D1/D2 evidence.
    let cap = 256 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    let payload = "q".repeat(400);
    for i in 0..750u64 {
        let mut e = ev(i * 2 + 1);
        e.path = Some(payload.clone());
        store.append(&e).unwrap();
        let mut kept = Event::new(
            EventKind::CanaryTouch,
            Sensor::Canary,
            Fidelity::High,
            "2026-12-02T09:15:00.000Z",
            i * 2 + 2,
        );
        kept.path = Some(payload.clone());
        store.append(&kept).unwrap();
    }

    let replay = store.replay().unwrap();
    assert!(replay.events.len() < 1_500, "cap evicted nothing");
    assert!(
        replay.trims > 0,
        "no trim was recognised although rows were evicted"
    );
    assert!(
        replay.issues.is_empty(),
        "eviction read as tampering: {:?}",
        replay.issues
    );
    assert!(store.is_intact().unwrap());

    // The record lives in the store, so a restart must still read the gap as a trim.
    drop(store);
    let store = Store::open(&path).unwrap();
    let replay = store.replay().unwrap();
    assert!(
        replay.trims > 0,
        "the trim record did not survive a restart"
    );
    assert!(
        replay.issues.is_empty(),
        "restart read the trim as tampering: {:?}",
        replay.issues
    );

    // Bounded: one id per survivor whose `prev` points at a removed row, never one
    // entry per evicted row.
    let conn = rusqlite::Connection::open(&path).unwrap();
    let recorded: i64 = conn
        .query_row("SELECT COUNT(*) FROM evicted_events", [], |r| r.get(0))
        .unwrap();
    drop(conn);
    assert!(recorded > 0, "the trim left no record");
    assert!(
        recorded as usize <= store.count().unwrap(),
        "{recorded} trim ids for {} live rows",
        store.count().unwrap()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_evict_does_not_hide_tamper() {
    let dir = std::env::temp_dir().join("agenthound-store-test-evict-tamper");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let cap = 256 * 1024;
    let store = Store::open_with_capacity(&path, cap).unwrap();
    let payload = "w".repeat(400);
    for i in 0..750u64 {
        let mut e = ev(i * 2 + 1);
        e.path = Some(payload.clone());
        store.append(&e).unwrap();
        let mut kept = Event::new(
            EventKind::CanaryTouch,
            Sensor::Canary,
            Fidelity::High,
            "2026-12-02T09:15:00.000Z",
            i * 2 + 2,
        );
        kept.path = Some(payload.clone());
        store.append(&kept).unwrap();
    }
    assert!(store.count().unwrap() > 10, "the cap drained the store");
    assert!(
        store.is_intact().unwrap(),
        "the trim itself must replay clean"
    );

    // Break the last link out of band: its `prev` names a survivor, not an evicted
    // row, so it is tampering and has to be reported.
    let last_prev = store
        .read_all()
        .unwrap()
        .last()
        .unwrap()
        .prev
        .clone()
        .unwrap();
    let fabricated = "0".repeat(64);
    let conn = rusqlite::Connection::open(&path).unwrap();
    let last_payload: String = conn
        .query_row(
            "SELECT payload FROM events ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let tampered = last_payload.replace(last_prev.as_str(), &fabricated);
    assert_ne!(last_payload, tampered);
    conn.execute(
        "UPDATE events SET payload = ?1 WHERE rowid = (SELECT MAX(rowid) FROM events)",
        rusqlite::params![tampered],
    )
    .unwrap();
    drop(conn);

    let issues = store.verify().unwrap();
    assert!(
        issues.iter().any(|issue| matches!(
            issue,
            ChainIssue::PrevMismatch { found, .. }
                if found.as_ref() == Some(&EventId::new(fabricated.clone()))
        )),
        "a real PrevMismatch was swallowed: {issues:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_record_tamper_stores_log_tamper() {
    let dir = std::env::temp_dir().join("agenthound-store-test-tamper-record");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let _ = std::fs::remove_file(&path);

    let store = Store::open(&path).unwrap();
    store.append(&ev(1)).unwrap();
    store.append(&ev(2)).unwrap();
    assert!(store.is_intact().unwrap());

    // tamper with a row out of band
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE events SET payload = REPLACE(payload, 'file.read', 'file.write') WHERE rowid = 2",
        [],
    )
    .unwrap();
    drop(conn);

    let store2 = Store::open(&path).unwrap();
    let issues = store2.verify().unwrap();
    assert_eq!(issues.len(), 1);
    let issue = issues[0].clone();

    let before = store2.count().unwrap();
    let id = store2.record_tamper(&issue).unwrap();
    assert_eq!(store2.count().unwrap(), before + 1);

    let all = store2.read_all().unwrap();
    let last = all.last().unwrap();
    assert_eq!(last.kind, EventKind::LogTamper);
    assert_eq!(last.id.as_ref().unwrap(), &id);
    assert!(last.class.as_ref().unwrap().contains("row 2"));

    // the historical break is still reported; the new row does not erase it
    assert!(!store2.verify().unwrap().is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

/// T-145: a writer that just reopened the file needs the chain's head to keep its own clock above
/// it; the store exposes the last stored `mono` for exactly that.
#[test]
fn mono_head_mono_is_the_last_stored_value() {
    let dir = std::env::temp_dir().join("agenthound-store-test-mono-head");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");

    let store = Store::open(&path).unwrap();
    assert_eq!(store.head_mono(), None, "a fresh store has no head");
    store.append(&ev(7)).unwrap();
    store.append(&ev(20)).unwrap();
    assert_eq!(store.head_mono(), Some(20));
    drop(store);

    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened.head_mono(),
        Some(20),
        "a restart resumes the chain, and the writer has to start above it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// T-148: triage is a decision about an incident, not a fact about the process that made it, so
/// the store keeps it and a reopen reads it back unchanged.
#[test]
fn store_triage_survives_a_reopen() {
    let dir = std::env::temp_dir().join("agenthound-store-test-triage");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");

    let store = Store::open(&path).unwrap();
    assert_eq!(store.triage("inc-1").unwrap(), None, "no decision yet");
    store.acknowledge("inc-1").unwrap();
    store.snooze("inc-1", 1_800_000_000).unwrap();
    // A second incident keeps its own row.
    store.snooze("inc-2", 1_900_000_000).unwrap();
    drop(store);

    let reopened = Store::open(&path).unwrap();
    assert_eq!(
        reopened.triage("inc-1").unwrap(),
        Some(Triage {
            acknowledged: true,
            snoozed_until: Some(1_800_000_000)
        })
    );
    assert_eq!(
        reopened.triage("inc-2").unwrap(),
        Some(Triage {
            acknowledged: false,
            snoozed_until: Some(1_900_000_000)
        }),
        "a snooze is not an acknowledgement"
    );
    assert_eq!(reopened.triage("inc-3").unwrap(), None);

    // Acknowledging again does not erase the snooze window.
    reopened.acknowledge("inc-2").unwrap();
    assert_eq!(
        reopened.triage("inc-2").unwrap().unwrap().snoozed_until,
        Some(1_900_000_000)
    );

    let _ = std::fs::remove_dir_all(&dir);
}

fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// Positive: a fresh store directory is `0700` and every file in it is `0600` (T-161).
#[test]
fn store_mode_fresh_files_are_private() {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-store-mode-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    // Not created here: `Store::open` makes the directory the daemon would.
    let path = dir.join("events.db");
    let store = Store::open(&path).unwrap();
    store.append(&ev(1)).unwrap();

    assert_eq!(mode_of(&dir), 0o700, "the data directory is 0700");
    assert_eq!(mode_of(&path), 0o600, "the store is 0600");
    for suffix in ["-wal", "-shm"] {
        let sidecar = PathBuf::from(format!("{}{suffix}", path.display()));
        assert!(sidecar.exists(), "{suffix} exists while the store is open");
        assert_eq!(mode_of(&sidecar), 0o600, "{suffix} is 0600");
    }

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: a directory that already exists looser is tightened on open, not trusted.
#[test]
fn store_mode_loose_directory_is_tightened() {
    let dir = std::env::temp_dir().join(format!(
        "agenthound-store-mode-loose-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o775)).unwrap();
    }
    assert_eq!(mode_of(&dir), 0o775, "the fixture starts group-readable");

    let store = Store::open(dir.join("events.db")).unwrap();
    assert_eq!(
        mode_of(&dir),
        0o700,
        "opening the store tightens a pre-existing directory"
    );

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

/// §2's first-seen table, walked by days rather than waited out: `now` is a parameter.
const DAY: i64 = 86_400;

#[test]
fn store_first_seen_a_host_after_the_observation_period_is_first_seen() {
    let dir = std::env::temp_dir().join("agenthound-store-test-first-seen");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();

    assert_eq!(
        store.destination_observation_start(10 * DAY).unwrap(),
        10 * DAY,
        "the table starts observing when it is first asked"
    );
    assert!(
        store
            .note_destination("api.example.test", 17 * DAY)
            .unwrap(),
        "a host never seen before, on day 7 of the observation, is first-seen"
    );
    assert!(
        !store
            .note_destination("api.example.test", 17 * DAY + 60)
            .unwrap(),
        "the same host again is not new"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_first_seen_a_host_inside_the_observation_period_is_not() {
    let dir = std::env::temp_dir().join("agenthound-store-test-first-seen-early");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();

    store.destination_observation_start(DAY).unwrap();
    assert!(
        !store.note_destination("api.example.test", 4 * DAY).unwrap(),
        "three days of observation is not enough — every domain is new on day one"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_first_seen_a_host_seen_on_the_first_day_is_not_new_later() {
    let dir = std::env::temp_dir().join("agenthound-store-test-first-seen-known");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();

    store.destination_observation_start(DAY).unwrap();
    assert!(
        !store
            .note_destination("api.example.test", DAY + 60)
            .unwrap()
    );
    assert!(
        !store
            .note_destination("api.example.test", 20 * DAY)
            .unwrap(),
        "a host the table has held for nineteen days is not new"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn store_first_seen_a_host_last_seen_thirty_one_days_ago_is_new_again() {
    let dir = std::env::temp_dir().join("agenthound-store-test-first-seen-window");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();

    store.destination_observation_start(0).unwrap();
    assert!(!store.note_destination("old.example.test", 0).unwrap());
    assert!(
        store
            .note_destination("old.example.test", 31 * DAY)
            .unwrap(),
        "a host outside the 30-day window is not in the table any more"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// T-190 — ARCHITECTURE §8's retention runs
// ---------------------------------------------------------------------------

/// An RFC 3339 stamp `seconds` before now, so a fixture can sit just inside or past a window.
fn ago(seconds: i64) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    time::OffsetDateTime::from_unix_timestamp(now - seconds)
        .unwrap()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap()
}

fn store_at(name: &str) -> (PathBuf, Store) {
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.db");
    let store = Store::open(&path).unwrap();
    (dir, store)
}

/// A D1/D2 row (a config change keeps 30 days).
fn config_at(mono: u64, ts: &str) -> Event {
    let mut event = Event::new(
        EventKind::ConfigChange,
        Sensor::Config,
        Fidelity::High,
        ts,
        mono,
    );
    event.path = Some("~/.claude/settings.json".to_string());
    event
}

fn incident_at(id: &str, seconds_ago: i64) -> Incident {
    Incident {
        incident_id: id.to_string(),
        rule: "AI-REL-001".to_string(),
        tier: "D2".to_string(),
        severity: "critical".to_string(),
        score: 82,
        title: "the endpoint moved".to_string(),
        evidence: Vec::new(),
        created_ts: ago(seconds_ago),
        allowlisted: false,
        rules: vec!["AI-REL-001".to_string()],
    }
}

/// Positive: a retention pass removes each class past its window, records every removed id so the
/// chain replays as a trim, and takes a 100-day incident and its triage with it (T-190).
#[test]
fn store_prune_records_the_trim_and_takes_old_incidents() {
    let (dir, store) = store_at("agenthound-store-test-prune-trim");
    let day = 86_400;
    let mut raw = ev(2);
    raw.ts = ago(2 * day);
    store.append(&config_at(1, &ago(40 * day))).unwrap();
    store.append(&raw).unwrap();
    store.append(&config_at(3, &ago(0))).unwrap();
    store
        .record_incident(&incident_at("AI-REL-001:old", 100 * day))
        .unwrap();
    store
        .record_incident(&incident_at("AI-REL-001:fresh", 10 * day))
        .unwrap();
    store.acknowledge("AI-REL-001:old").unwrap();

    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let report = store.prune_at_unix(now, &BTreeMap::new()).unwrap();

    assert_eq!(
        report.events, 2,
        "the 40-day config row and the 2-day read: {report:?}"
    );
    assert_eq!(report.incidents, 1, "the 100-day incident: {report:?}");
    assert_eq!(report.triage, 1, "its triage went with it: {report:?}");
    assert_eq!(store.count().unwrap(), 1, "the fresh row stays");
    assert_eq!(
        store.incidents().unwrap().len(),
        1,
        "the 10-day incident stays"
    );
    assert!(
        store.triage("AI-REL-001:old").unwrap().is_none(),
        "the acknowledged incident's triage went with it"
    );
    // The trim, not a tamper: the surviving row's `prev` names a pruned id.
    assert!(
        store.verify().unwrap().is_empty(),
        "a retention delete must replay as a trim: {:?}",
        store.verify().unwrap()
    );
    assert!(
        report.next_due.is_some(),
        "the pass says when the next row falls due: {report:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// Positive: `storage.retention.*` widens a class past its default and narrows another, and the
/// class the user did not name keeps its table window (T-190).
#[test]
fn store_prune_honours_a_storage_retention_override() {
    let (dir, store) = store_at("agenthound-store-test-prune-override");
    let day = 86_400;
    let mut raw = ev(1);
    raw.ts = ago(2 * day);
    store.append(&raw).unwrap();
    store.append(&config_at(2, &ago(40 * day))).unwrap();
    store.append(&config_at(3, &ago(0))).unwrap();
    store
        .record_incident(&incident_at("AI-REL-001:old", 100 * day))
        .unwrap();

    let mut retention = BTreeMap::new();
    retention.insert("raw_file_read".to_string(), 30);
    retention.insert("d1d2".to_string(), 10);
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let report = store.prune_at_unix(now, &retention).unwrap();

    assert_eq!(
        report.events, 1,
        "only the 40-day config row goes: {report:?}"
    );
    assert_eq!(
        report.incidents, 1,
        "the incident keeps the 90-day default the override did not name: {report:?}"
    );
    assert_eq!(store.count().unwrap(), 2, "the widened read stays");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Negative: nothing inside its window is touched, and the pass reports the moment the first row
/// falls due (T-190).
#[test]
fn store_prune_keeps_what_is_inside_its_window() {
    let (dir, store) = store_at("agenthound-store-test-prune-young");
    let day = 86_400;
    let mut raw = ev(1);
    raw.ts = ago(20 * 3600);
    store.append(&raw).unwrap();
    store.append(&config_at(2, &ago(29 * day))).unwrap();
    store
        .record_incident(&incident_at("AI-REL-001:young", 89 * day))
        .unwrap();

    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let report = store.prune_at_unix(now, &BTreeMap::new()).unwrap();

    assert_eq!(report.rows(), 0, "nothing is due yet: {report:?}");
    assert_eq!(store.count().unwrap(), 2);
    assert_eq!(store.incidents().unwrap().len(), 1);
    // The raw read keeps one day, so it falls due four hours from the fixture's stamp.
    let raw_due = parse_rfc3339(&raw.ts).unwrap() + day + 1;
    assert_eq!(
        report.next_due,
        Some(raw_due),
        "the earliest expiry is the read's"
    );
    assert!(store.verify().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- §6.1 allowlist add: the row and its event in one transaction (T-265) ----

fn allow_audit(mono: u64, value: &str) -> Event {
    let mut event = Event::new(
        EventKind::AllowlistAdd,
        Sensor::Daemon,
        Fidelity::High,
        "2026-12-06T10:00:00.000Z",
        mono,
    );
    let _ = event.set_extra("value", serde_json::json!(value));
    event
}

#[test]
fn allowlist_tx_writes_row_and_event_together() {
    let dir = std::env::temp_dir().join("agenthound-allowlist-tx-positive");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();

    let audit = allow_audit(1, "https://api.example.com");
    let (entry, id) = store
        .add_allow_audited(
            "destination",
            "https://api.example.com",
            "a reviewed API",
            "uid:1000",
            "2026-12-06T10:00:00.000Z",
            &audit,
        )
        .unwrap();

    let rows = store.allowlist().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].entry_id, entry.entry_id);
    let event = store
        .get(id.as_str())
        .unwrap()
        .expect("the event is stored");
    assert!(matches!(event.kind, EventKind::AllowlistAdd));
    assert_eq!(store.count().unwrap(), 1);
    assert!(store.verify().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn allowlist_tx_rolls_back_row_when_event_fails() {
    let dir = std::env::temp_dir().join("agenthound-allowlist-tx-negative");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Store::open(dir.join("t.db")).unwrap();
    store.append(&ev(10)).unwrap();

    // mono 5 regresses behind the head at 10, so the chain refuses to seal the event after the
    // row has already been inserted inside the transaction.
    let audit = allow_audit(5, "https://api.example.com");
    let result = store.add_allow_audited(
        "destination",
        "https://api.example.com",
        "a reviewed API",
        "uid:1000",
        "2026-12-06T10:00:00.000Z",
        &audit,
    );
    assert!(matches!(
        result,
        Err(StoreError::Chain(ChainError::MonoRegressed { .. }))
    ));
    assert!(store.allowlist().unwrap().is_empty(), "no row survives");
    assert_eq!(store.count().unwrap(), 1, "no event survives");
    assert_eq!(store.head_mono(), Some(10), "the head did not move");

    // The next normal append chains onto the unchanged head.
    store.append(&ev(11)).unwrap();
    assert_eq!(store.count().unwrap(), 2);
    assert!(store.verify().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
