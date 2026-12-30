//! `SqliteOptions::sqlite_cache_mb` (29 December 2026; provisional): how much of the file each connection keeps in memory once read.
//!
//! The setting cannot be asked of the store, so it is seen by what it does: the bytes SQLite has allocated in this process
//! (`sqlite3_memory_used`) after a store read 12 MB of pages. That count is of the whole process, so this file has ONE test, and no other
//! store is open while it counts. SQLite only.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use datumesh_core::Resolver;
use datumesh_store::{SqliteOptions, SqliteStore, Store};

const ROWS: usize = 6_000;
const MB: i64 = 1 << 20;

/// What SQLite has allocated in this process.
fn used() -> i64 {
    // SAFETY: it takes nothing and reads a counter, under SQLite's own lock.
    unsafe { rusqlite::ffi::sqlite3_memory_used() }
}

fn hash(i: usize) -> String {
    format!("{i:064x}")
}

/// Receipts enough for some 12 MB of pages, two on each page: written past the store, which would check their signatures.
fn fill(db: &TestDb) {
    let c = db.lite().conn();
    let zeros = "0".repeat(64);
    let n = c
        .execute(
            &format!(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < {ROWS}),
                      r(h) AS (SELECT substr('{zeros}' || printf('%x', i), -64) FROM n)
                 INSERT INTO receipts (hash, bytes, cell_id, tx, fn_hash, publisher, asof, value_type, value)
                 SELECT h, CAST(json_object('asof', '2024-01-01T00:00:00.000000Z', 'pad', hex(zeroblob(700)),
                                            'type', 'number', 'value', '1') AS BLOB),
                        h, '2024-01-01T00:00:00.000000Z', h, 'rates.example.org', '2024-01-01T00:00:00.000000Z', 'number', '1'
                   FROM r"
            ),
            [],
        )
        .unwrap();
    assert_eq!(n, ROWS);
}

/// Reads every receipt, one call each.
fn read_all(s: &SqliteStore) {
    for i in 1..=ROWS {
        assert!(s.receipt(&hash(i)).is_some_and(|b| b.len() > 1_400), "receipt {i}");
    }
}

/// What a store opened with `options` holds in memory once it has read everything with one connection.
fn held(db: &TestDb, options: SqliteOptions) -> i64 {
    let before = used();
    let s = db.lite().store_with(options);
    read_all(&s);
    let held = used() - before;
    drop(s);
    let left = used() - before;
    assert!(left < MB, "given back when it is closed: {left} bytes left");
    held
}

#[test]
fn each_connection_keeps_as_many_pages_as_the_option_says() {
    let db = TestDb::migrated(Backend::Sqlite);
    fill(&db);
    let plain = |pragma: &str| -> i64 { db.lite().conn().query_row(pragma, [], |r| r.get(0)).unwrap() };
    let (size, default) = (plain("PRAGMA page_count"), plain("PRAGMA cache_size"));

    // The default is SQLite's own 2 MB, as before, and 0 is the default.
    let unset = held(&db, SqliteOptions::new());
    assert!(unset > MB && unset < 4 * MB, "not set: {unset} bytes");
    let zero = held(&db, SqliteOptions::new().sqlite_cache_mb(0));
    assert!((zero - unset).abs() < MB / 2, "0: {zero} bytes, not set: {unset}");
    // Less, and all that was read.
    let one = held(&db, SqliteOptions::new().sqlite_cache_mb(1));
    assert!(one < unset - MB / 2, "1 MB: {one} bytes, not set: {unset}");
    let all = held(&db, SqliteOptions::new().sqlite_cache_mb(32));
    assert!(all > 10 * MB && all < 34 * MB, "32 MB: {all} bytes");
    // More than SQLite can count is the most it can, not an error and not a small one.
    let most = held(&db, SqliteOptions::new().sqlite_cache_mb(usize::MAX));
    assert!(most > 10 * MB, "the most: {most} bytes");
    // Nothing about the file: a connection of another program has its own.
    assert_eq!((plain("PRAGMA page_count"), plain("PRAGMA cache_size")), (size, default));

    // A connection opened later has it too. The first one waits at the barrier for a writer in flight (or, if a read got to it
    // first, a new one waits there), so calls on two threads at once cannot all go through one connection: whichever pair of
    // calls overlaps has the store open another, and each keeps reading until its own cache is as full. Which thread meets the
    // barrier first does not matter; the loops end at the memory, with the clock only as the guard.
    let before = used();
    let options = SqliteOptions::new().sqlite_cache_mb(32).barrier_timeout(Duration::from_secs(60));
    let s = Arc::new(db.lite().store_with(options));
    read_all(&s);
    let writer = db.lite().conn();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let waiting = {
        let s = s.clone();
        std::thread::spawn(move || s.barrier().unwrap())
    };
    let start = Instant::now();
    let other = {
        let s = s.clone();
        std::thread::spawn(move || {
            while used() - before < 20 * MB && start.elapsed() < Duration::from_secs(50) {
                read_all(&s);
            }
        })
    };
    while used() - before < 20 * MB {
        assert!(
            start.elapsed() < Duration::from_secs(50),
            "the second holds as much: {} bytes in all",
            used() - before
        );
        read_all(&s);
    }
    other.join().unwrap();
    assert!(!waiting.is_finished(), "the barrier still waits");
    writer.execute_batch("ROLLBACK").unwrap();
    waiting.join().unwrap();
}
