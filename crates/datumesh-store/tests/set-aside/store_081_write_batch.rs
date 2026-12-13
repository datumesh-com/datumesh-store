//! The write batch (0.8.1, piece 3: CONTRACT-piece3-store-batch.md): one transaction held open across many calls of
//! one store object, committed with one sync.
//!
//! * `Store::write_batch(&self) -> Result<WriteBatch<'_>>` opens it; `WriteBatch::commit(self) -> Result<()>` commits
//!   it; a `WriteBatch` dropped without `commit` rolls back, leaving nothing.
//! * While it is open, every call on that store object (from any thread) runs inside the batch: its reads see the
//!   batch's own uncommitted writes (the http crate's publish code reads while it writes). Every other store object,
//!   connection and process sees nothing of it until the commit, then all of it at once.
//! * A put that fails inside a batch fails as it does outside one, leaves nothing of its own, and the batch goes on.
//! * One commit per batch: on SQLite one commit record in the write-ahead log (with `synchronous = FULL`, one sync);
//!   on PostgreSQL every row the batch wrote carries one transaction id (`xmin`).
//!
//! Both backends, except where a test says SQLite (the log, other processes, another writer waiting).
//! Written before the feature: on 0.8.0 this file does not compile (`write_batch`, `WriteBatch` are missing).

#[macro_use]
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::*;
use datumesh_core::{Cell, Receipt, Type};
use datumesh_store::{CellWrite, Error, SqliteOptions, SqliteStore, Store, WriteBatch};

const FN: &str = "slices.example.org/f";
const TABLES: [&str; 6] = ["receipts", "versions", "cells", "cell_args", "descriptors", "name_bindings"];

fn day(d: u32) -> String {
    format!("2024-01-{d:02}T00:00:00.000000Z")
}

fn descriptor(body: &str) -> Vec<u8> {
    stored_descriptor(&[("k", Type::Number), ("s", Type::String)], body)
}

fn cell_of(h: &str, k: u32, s: &str) -> Cell {
    slice_cell("f", h, &[("k", sc(Type::Number, &k.to_string())), ("s", sc(Type::String, s))])
}

fn hash_of(bytes: &[u8]) -> String {
    Receipt::from_json(bytes).unwrap().hash().to_string()
}

/// `n` cells of function hash `h` (k = from..from+n, s = "x"), each with a signed receipt at `tx`: (cell id, bytes).
fn cells(h: &str, from: u32, n: u32, tx: &str) -> Vec<(String, Vec<u8>)> {
    (from..from + n)
        .map(|k| {
            let c = cell_of(h, k, "x");
            (c.id(), slice_receipt(&c, &format!("{k}.5"), tx, tx))
        })
        .collect()
}

/// Puts each receipt and its version at `tx`, one call each.
fn put_all(s: &dyn Store, items: &[(String, Vec<u8>)], tx: &str) -> Vec<String> {
    items
        .iter()
        .map(|(id, bytes)| {
            let h = s.put_receipt(bytes).unwrap();
            s.put_version(id, tx, &h).unwrap();
            h
        })
        .collect()
}

/// The row counts of `TABLES`, read on a raw connection (not the store under test).
fn counts(db: &TestDb) -> Vec<i64> {
    TABLES.iter().map(|t| db.count(t)).collect()
}

/// The store, with the descriptor of `f` held (not bound) before any batch: (store, its hash).
fn setup(db: &TestDb) -> (TStore, String) {
    let s = slice_store(db);
    let h = s.put_descriptor(&descriptor("f")).unwrap();
    (s, h)
}

// ---- Visibility -------------------------------------------------------------------------------------------------

fn writes_become_visible_elsewhere_only_at_commit_all_at_once(b: Backend) {
    let db = TestDb::migrated(b);
    let (s, h) = setup(&db);
    let other = db.open_again();
    let before = counts(&db);
    let items = cells(&h, 0, 50, &day(2));
    let batch: WriteBatch<'_> = s.write_batch().unwrap();
    let hashes = put_all(&*s, &items, &day(2));
    s.bind_name(FN, &h, &day(1)).unwrap();
    // Nothing yet for anyone else: another store object, a raw connection.
    assert_eq!(counts(&db), before, "a raw connection sees nothing of an open batch");
    for ((id, _), rh) in items.iter().zip(&hashes) {
        assert!(other.receipt(rh).is_none(), "another store sees no receipt of an open batch");
        assert_eq!(other.latest(id).unwrap(), None, "another store sees no version of an open batch");
    }
    assert_eq!(other.resolve_name(FN, &day(3)).unwrap(), None, "nor its binding");
    batch.commit().unwrap();
    // All of it, at once.
    let after = counts(&db);
    assert_eq!(after[0] - before[0], 50, "receipts: {before:?} -> {after:?}");
    assert_eq!(after[1] - before[1], 50, "versions: {before:?} -> {after:?}");
    assert_eq!(after[5] - before[5], 1, "the binding: {before:?} -> {after:?}");
    for ((id, bytes), rh) in items.iter().zip(&hashes) {
        assert_eq!(other.receipt(rh).as_deref(), Some(&jcs(bytes)[..]), "the receipt's bytes as put");
        let v = other.latest(id).unwrap().expect("a version after the commit");
        assert_eq!((v.tx.as_str(), v.receipt_hash.as_str()), (day(2).as_str(), rh.as_str()));
    }
    assert_eq!(other.resolve_name(FN, &day(3)).unwrap().as_deref(), Some(h.as_str()));
}

/// Another connection polls the counts while five batches of 40 cells commit: it sees whole batches only.
fn a_polling_reader_sees_whole_batches_only(b: Backend) {
    let db = TestDb::migrated(b);
    let (s, h) = setup(&db);
    let (base_r, base_v) = (db.count("receipts"), db.count("versions"));
    let done = std::sync::atomic::AtomicBool::new(false);
    let seen = std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut seen = std::collections::BTreeSet::new();
            while !done.load(std::sync::atomic::Ordering::SeqCst) {
                let row = db.texts("SELECT CAST((SELECT count(*) FROM receipts) AS TEXT), CAST((SELECT count(*) FROM versions) AS TEXT)");
                let (r, v): (i64, i64) = (row[0][0].parse().unwrap(), row[0][1].parse().unwrap());
                seen.insert((r, v));
            }
            seen
        });
        for round in 0..5u32 {
            let batch = s.write_batch().unwrap();
            for (id, bytes) in cells(&h, round * 40, 40, &day(2)) {
                let rh = s.put_receipt(&bytes).unwrap();
                s.put_version(&id, &day(2), &rh).unwrap();
                std::thread::sleep(Duration::from_millis(1));
            }
            batch.commit().unwrap();
        }
        done.store(true, std::sync::atomic::Ordering::SeqCst);
        reader.join().unwrap()
    });
    assert!(seen.iter().any(|(_, v)| *v == base_v + 200), "the reader saw the end: {seen:?}");
    for (r, v) in &seen {
        assert_eq!(r - base_r, v - base_v, "receipts and versions commit together: {seen:?}");
        assert_eq!((v - base_v) % 40, 0, "a whole batch, never part of one: {seen:?}");
    }
}

// ---- Reads inside the batch ---------------------------------------------------------------------------------------

/// What the http crate's publish code does inside one group: a descriptor, a binding, then the cells of the function
/// it bound, reading as it goes (the binding, the latest versions, the receipts), all before the commit.
fn reads_inside_the_batch_see_its_own_writes(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let desc = descriptor("g");
    let h = fn_hash_of(&desc);
    let batch = s.write_batch().unwrap();
    assert_eq!(s.put_descriptor(&desc).unwrap(), h);
    assert!(s.descriptor(&h).is_some(), "the descriptor put in the batch");
    s.bind_name(FN, &h, &day(1)).unwrap();
    assert_eq!(s.resolve_name(FN, &day(2)).unwrap().as_deref(), Some(h.as_str()), "the binding made in the batch");
    assert_eq!(s.resolve_binding(FN, &day(2)).unwrap().map(|b| b.fn_hash), Some(h.clone()));
    // The cells of the function bound above, through put_cells as the publish code writes them.
    let items = cells(&h, 0, 30, &day(2));
    let d2 = day(2);
    let writes: Vec<CellWrite<'_>> =
        items.iter().map(|(id, bytes)| CellWrite::new(bytes, Some((id.as_str(), d2.as_str())))).collect();
    let hashes = s.put_cells(&writes).unwrap();
    let ids: Vec<&str> = items.iter().map(|(id, _)| id.as_str()).collect();
    let latest = s.latest_many(&ids).unwrap();
    let hs: Vec<&str> = hashes.iter().map(String::as_str).collect();
    let receipts = s.receipts_many(&hs).unwrap();
    for (i, (id, bytes)) in items.iter().enumerate() {
        assert_eq!(s.receipt(&hashes[i]).as_deref(), Some(&jcs(bytes)[..]), "the receipt put in the batch");
        assert_eq!(receipts[i].as_deref(), Some(&jcs(bytes)[..]), "receipts_many in the batch");
        let v = latest[i].as_ref().expect("latest_many sees the version put in the batch");
        assert_eq!(v.receipt_hash, hashes[i]);
        assert_eq!(s.version_asof(id, &day(3)).unwrap().map(|v| v.receipt_hash), Some(hashes[i].clone()));
        assert_eq!(s.versions(id, &day(1), &day(3)).unwrap().len(), 1);
    }
    // A later version of a cell written in the batch: its checks read the batch's first version.
    let (id0, _) = &items[0];
    let c0 = cell_of(&h, 0, "x");
    let second = slice_receipt(&c0, "99", &day(4), &day(4));
    let h2 = s.put_receipt(&second).unwrap();
    s.put_version(id0, &day(4), &h2).unwrap();
    assert_eq!(s.latest(id0).unwrap().map(|v| v.receipt_hash), Some(h2.clone()));
    assert_eq!(s.versions(id0, &day(1), &day(5)).unwrap().len(), 2, "both versions, in the batch");
    // Another thread with the same store object is inside the batch too.
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                assert!(s.receipt(&h2).is_some(), "another thread of the same store object sees the batch");
                assert_eq!(s.resolve_name(FN, &day(2)).unwrap().as_deref(), Some(h.as_str()));
            })
            .join()
            .unwrap();
    });
    // The barrier does not wait for the batch it is in (the batch holds the write lock).
    let t = Instant::now();
    s.barrier().unwrap();
    assert!(t.elapsed() < Duration::from_secs(2), "the barrier inside a batch returns at once: {:?}", t.elapsed());
    batch.commit().unwrap();
    let other = db.open_again();
    assert_eq!(other.latest(id0).unwrap().map(|v| v.receipt_hash), Some(h2));
    assert_eq!(other.resolve_name(FN, &day(2)).unwrap().as_deref(), Some(h.as_str()));
}

// ---- Rollback and failures --------------------------------------------------------------------------------------

fn a_batch_dropped_without_commit_leaves_nothing(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let before = counts(&db);
    let desc = descriptor("dropped");
    let h = fn_hash_of(&desc);
    let items = cells(&h, 0, 20, &day(2));
    {
        let _batch = s.write_batch().unwrap();
        s.put_descriptor(&desc).unwrap();
        s.bind_name(FN, &h, &day(1)).unwrap();
        put_all(&*s, &items, &day(2));
        assert!(s.descriptor(&h).is_some(), "inside, the batch's writes are seen");
    }
    assert_eq!(counts(&db), before, "nothing of a dropped batch, in any table");
    assert!(s.descriptor(&h).is_none(), "the store object itself sees nothing of it");
    assert_eq!(s.resolve_name(FN, &day(2)).unwrap(), None);
    assert_eq!(s.latest(&items[0].0).unwrap(), None);
    // The store goes on: the same writes, outside a batch and then in a new batch, succeed.
    s.put_descriptor(&desc).unwrap();
    s.bind_name(FN, &h, &day(1)).unwrap();
    let batch = s.write_batch().unwrap();
    put_all(&*s, &items, &day(2));
    batch.commit().unwrap();
    assert_eq!(db.count("versions") - before[1], 20);
}

fn a_failing_put_inside_a_batch_fails_as_outside_leaves_nothing_of_itself_and_the_batch_goes_on(b: Backend) {
    let db = TestDb::migrated(b);
    let (s, h) = setup(&db);
    let before = counts(&db);
    let items = cells(&h, 0, 3, &day(2));
    let batch = s.write_batch().unwrap();
    let h0 = s.put_receipt(&items[0].1).unwrap();
    s.put_version(&items[0].0, &day(2), &h0).unwrap();
    // A version of a receipt that is not stored.
    let missing = hash_of(&items[1].1);
    let e = s.put_version(&items[1].0, &day(2), &missing).expect_err("no such receipt");
    assert!(matches!(e, Error::NotFound { what: "receipt", .. }), "{e:?}");
    // A version naming another cell's receipt.
    let e = s.put_version(&items[2].0, &day(2), &h0).expect_err("another cell's receipt");
    assert!(matches!(e, Error::Mismatch { what: "cell_id", .. }), "{e:?}");
    // A receipt that does not verify (its value changed after signing) stores nothing.
    let good = String::from_utf8(jcs(&items[2].1)).unwrap();
    let bad = good.replacen("\"2.5\"", "\"3.5\"", 1);
    assert_ne!(bad, good, "the value is changed: {good}");
    assert!(s.put_receipt(bad.as_bytes()).is_err(), "a receipt that does not verify");
    // The batch goes on.
    let h2 = s.put_receipt(&items[2].1).unwrap();
    s.put_version(&items[2].0, &day(2), &h2).unwrap();
    batch.commit().unwrap();
    let after = counts(&db);
    assert_eq!(after[0] - before[0], 2, "two receipts, nothing of the failed puts: {before:?} -> {after:?}");
    assert_eq!(after[1] - before[1], 2, "two versions: {before:?} -> {after:?}");
    assert_eq!(s.latest(&items[1].0).unwrap(), None);
}

fn a_second_batch_on_the_same_store_while_one_is_open_is_refused(b: Backend) {
    let db = TestDb::migrated(b);
    let (s, h) = setup(&db);
    let first = s.write_batch().unwrap();
    put_all(&*s, &cells(&h, 0, 2, &day(2)), &day(2));
    assert!(s.write_batch().is_err(), "one batch at a time on a store object");
    first.commit().unwrap();
    let again = s.write_batch().expect("a new batch once the first is committed");
    put_all(&*s, &cells(&h, 10, 2, &day(2)), &day(2));
    again.commit().unwrap();
    assert_eq!(db.count("versions"), 4);
}

// ---- One commit per batch ---------------------------------------------------------------------------------------

/// The commit records of a SQLite write-ahead log, from its start to the first frame of another generation (salt):
/// one per committed write transaction. With `synchronous = FULL` (the store's default) each is one sync of the log.
fn wal_commits(db_path: &Path) -> usize {
    let mut wal = db_path.as_os_str().to_owned();
    wal.push("-wal");
    let Ok(bytes) = std::fs::read(PathBuf::from(wal)) else { return 0 };
    if bytes.len() < 32 {
        return 0;
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let page = be(&bytes[8..12]) as usize;
    let (salt1, salt2) = (&bytes[16..20], &bytes[20..24]);
    let (mut at, mut commits) = (32, 0);
    while at + 24 + page <= bytes.len() {
        let frame = &bytes[at..at + 24];
        if &frame[8..12] != salt1 || &frame[12..16] != salt2 {
            break;
        }
        if be(&frame[4..8]) != 0 {
            commits += 1;
        }
        at += 24 + page;
    }
    commits
}

/// Empties the log (a TRUNCATE checkpoint on a raw connection), so that what follows is counted from zero.
fn truncate_wal(db: &TestDb) {
    let c = db.lite().conn();
    let (busy, _, _): (i64, i64, i64) =
        c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    assert_eq!(busy, 0, "the checkpoint ran");
    assert_eq!(wal_commits(&db.lite().path), 0, "the log is empty");
}

#[test]
fn sqlite_one_batch_is_one_commit_of_the_log() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    // The counter works: 20 cells outside a batch are at least 20 commits (two a cell today).
    truncate_wal(&db);
    put_all(&*s, &cells(&h, 0, 20, &day(2)), &day(2));
    let unbatched = wal_commits(&db.lite().path);
    assert!(unbatched >= 20, "without a batch, a commit a put or more: {unbatched}");
    // 200 cells, a binding and a descriptor in one batch: one commit.
    truncate_wal(&db);
    let desc = descriptor("one-commit");
    let h2 = fn_hash_of(&desc);
    let batch = s.write_batch().unwrap();
    s.put_descriptor(&desc).unwrap();
    s.bind_name(FN, &h2, &day(1)).unwrap();
    put_all(&*s, &cells(&h2, 0, 200, &day(2)), &day(2));
    assert_eq!(wal_commits(&db.lite().path), 0, "nothing committed before the commit");
    batch.commit().unwrap();
    assert_eq!(wal_commits(&db.lite().path), 1, "one commit for the whole batch");
}

#[test]
fn pg_one_batch_is_one_transaction() {
    let db = TestDb::migrated(Backend::Pg);
    let (s, h) = setup(&db);
    let items = cells(&h, 0, 100, &day(2));
    let batch = s.write_batch().unwrap();
    let hashes = put_all(&*s, &items, &day(2));
    s.bind_name(FN, &h, &day(1)).unwrap();
    batch.commit().unwrap();
    let list = |xs: &[String]| xs.iter().map(|x| format!("'{x}'")).collect::<Vec<_>>().join(",");
    let ids: Vec<String> = items.iter().map(|(id, _)| id.clone()).collect();
    let n = db.int(&format!(
        "SELECT count(DISTINCT x)::bigint FROM (
           SELECT xmin::text AS x FROM receipts WHERE hash IN ({})
           UNION ALL SELECT xmin::text FROM versions WHERE cell_id IN ({})
           UNION ALL SELECT xmin::text FROM name_bindings WHERE fn_name = '{FN}') t",
        list(&hashes),
        list(&ids)
    ));
    assert_eq!(n, 1, "every row of the batch written by one transaction");
    // The counter works: two cells outside a batch are more than one transaction.
    let more = cells(&h, 500, 2, &day(2));
    let mh = put_all(&*s, &more, &day(2));
    let n = db.int(&format!("SELECT count(DISTINCT xmin::text)::bigint FROM receipts WHERE hash IN ({})", list(&mh)));
    assert_eq!(n, 2, "without a batch, a transaction a put");
}

// ---- SQLite: other writers and other processes -------------------------------------------------------------------

/// Another store object writing while a batch is open waits for the commit (the batch holds the write lock), then
/// succeeds: no `SQLITE_BUSY` reaches it within its busy timeout.
#[test]
fn sqlite_another_writer_waits_for_the_commit_and_succeeds() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    let other = db.open_again();
    let theirs = cells(&h, 900, 1, &day(3));
    let batch = s.write_batch().unwrap();
    put_all(&*s, &cells(&h, 0, 10, &day(2)), &day(2));
    let (committing, finished) = std::thread::scope(|scope| {
        let w = scope.spawn(|| {
            put_all(&*other, &theirs, &day(3));
            Instant::now()
        });
        std::thread::sleep(Duration::from_millis(500));
        let committing = Instant::now();
        batch.commit().unwrap();
        (committing, w.join().unwrap())
    });
    assert!(finished >= committing, "the other writer waited for the commit");
    assert_eq!(db.count("versions"), 11);
}

const CHILD_DB: &str = "DM_BATCH_CHILD_DB";

/// The reader process: counts receipts and versions in one read, as fast as it can, until the stop file appears;
/// writes every distinct pair seen. A no-op in an ordinary run.
#[test]
fn batch_child_reader() {
    let Ok(path) = std::env::var(CHILD_DB) else { return };
    let path = PathBuf::from(path);
    let dir = path.parent().unwrap().to_path_buf();
    let c = rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    c.busy_timeout(Duration::from_secs(30)).unwrap();
    std::fs::write(dir.join("reader-ready"), "").unwrap();
    let mut seen = std::collections::BTreeSet::new();
    loop {
        let stop = dir.join("reader-stop").exists();
        let pair: (i64, i64) = c
            .query_row("SELECT (SELECT count(*) FROM receipts), (SELECT count(*) FROM versions)", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        seen.insert(pair);
        if stop {
            break;
        }
    }
    let text: Vec<String> = seen.iter().map(|(r, v)| format!("{r} {v}")).collect();
    std::fs::write(dir.join("reader-seen.txt"), text.join("\n")).unwrap();
}

#[test]
fn sqlite_a_reader_in_another_process_sees_whole_batches_only() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    let base = db.count("versions");
    let dir = db.lite().dir.clone();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "batch_child_reader", "--nocapture", "--test-threads=1"])
        .env(CHILD_DB, &db.lite().path)
        .spawn()
        .unwrap();
    let t = Instant::now();
    while !dir.join("reader-ready").exists() {
        assert!(t.elapsed() < Duration::from_secs(60), "the reader started");
        std::thread::sleep(Duration::from_millis(10));
    }
    for round in 0..5u32 {
        let batch = s.write_batch().unwrap();
        for (id, bytes) in cells(&h, round * 100, 100, &day(2)) {
            let rh = s.put_receipt(&bytes).unwrap();
            s.put_version(&id, &day(2), &rh).unwrap();
        }
        batch.commit().unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    std::fs::write(dir.join("reader-stop"), "").unwrap();
    assert!(child.wait().unwrap().success(), "the reader ran");
    let text = std::fs::read_to_string(dir.join("reader-seen.txt")).unwrap();
    let seen: Vec<(i64, i64)> = text
        .lines()
        .map(|l| {
            let (r, v) = l.split_once(' ').unwrap();
            (r.parse().unwrap(), v.parse().unwrap())
        })
        .collect();
    assert!(seen.iter().any(|(_, v)| *v == base + 500), "the reader saw the end: {seen:?}");
    for (r, v) in &seen {
        assert_eq!(r - base, v - base, "receipts and versions together: {seen:?}");
        assert_eq!((v - base) % 100, 0, "whole batches only: {seen:?}");
    }
}

// ---- Unbatched calls and durability options are unchanged -------------------------------------------------------

/// With `durable(false)` a batch still commits once and its writes are kept (the option only changes when a commit
/// reaches the disk).
#[test]
fn sqlite_a_batch_on_a_store_that_is_not_durable() {
    let db = TestDb::migrated(Backend::Sqlite);
    let s = db.lite().store_with(SqliteOptions::new().durable(false));
    put_vector_keys(&s, &vector("receipt/stored-number"));
    s.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
    let h = s.put_descriptor(&descriptor("f")).unwrap();
    truncate_wal(&db);
    let batch = s.write_batch().unwrap();
    put_all(&s, &cells(&h, 0, 50, &day(2)), &day(2));
    batch.commit().unwrap();
    assert_eq!(wal_commits(&db.lite().path), 1);
    drop(s);
    let again = SqliteStore::open(&db.lite().path).unwrap();
    assert_eq!(again.latest(&cell_of(&h, 49, "x").id()).unwrap().map(|v| v.tx), Some(day(2)));
}

// ---- The public API ---------------------------------------------------------------------------------------------

#[test]
fn the_public_api_lists_the_write_batch() {
    let api = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../public-api.txt")).unwrap();
    for item in ["datumesh_store::Store::write_batch(&self)", "pub struct datumesh_store::WriteBatch", "commit(self)"] {
        assert!(api.lines().any(|l| l.contains(item)), "public-api.txt lists {item}");
    }
}

backends!(
    writes_become_visible_elsewhere_only_at_commit_all_at_once,
    a_polling_reader_sees_whole_batches_only,
    reads_inside_the_batch_see_its_own_writes,
    a_batch_dropped_without_commit_leaves_nothing,
    a_failing_put_inside_a_batch_fails_as_outside_leaves_nothing_of_itself_and_the_batch_goes_on,
    a_second_batch_on_the_same_store_while_one_is_open_is_refused,
);
