//! `put_cells` in one transaction a call (0.8.1, piece 3 as revised: CONTRACT-piece3-final.md; the planner's approval
//! in to/build 2026-12-13-04, section 1). No new store API: `SqliteStore` overrides `Store::put_cells`.
//!
//! * **One transaction a call** (SQLite): one `BEGIN IMMEDIATE`..`COMMIT`, so one commit record in the write-ahead
//!   log, one sync with `synchronous = FULL`. http 0.7.0 calls `put_cells` with up to 1,000 cells.
//! * **The default's results.** The items in order, with the checks and errors of `put_receipt` and `put_version`;
//!   the same hashes, rows and error as the trait's default (written out below as `default_put_cells`). A failing cell
//!   stops the call, as the default's loop does: the cells before it are kept, nothing after it is written, and its
//!   error is the call's. The one deliberate difference: the failing cell leaves nothing of itself (a savepoint), where
//!   the default keeps its receipt when only its version fails.
//! * **Whole calls** to a reader in another process; **durable at return** (a kill -9 straight after the return loses
//!   nothing of the call); **a kill mid-call** leaves nothing of that call.
//! * **PostgreSQL** keeps its own `put_cells` (since 0.4.3: one transaction, all or nothing); one test pins it.
//!
//! Before the change (store 0.8.0, the default loop: two transactions a cell): the one-commit, savepoint, whole-calls
//! and kill-mid-call tests fail; the default's results, durability at return and the PostgreSQL test pass (they pin
//! what must not change).

#[macro_use]
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::*;
use datumesh_core::{Cell, Receipt, Resolver, Type};
use datumesh_store::{CellWrite, Error, SqliteOptions, SqliteStore, Store};

const TABLES: [&str; 4] = ["receipts", "versions", "cells", "cell_args"];

fn day(d: u32) -> String {
    format!("2024-01-{d:02}T00:00:00.000000Z")
}

fn descriptor() -> Vec<u8> {
    stored_descriptor(&[("k", Type::Number), ("s", Type::String)], "put-cells")
}

fn cell_of(h: &str, k: u32) -> Cell {
    slice_cell("f", h, &[("k", sc(Type::Number, &k.to_string())), ("s", sc(Type::String, "x"))])
}

/// `n` cells of function hash `h` (k = from..from+n), each with a signed receipt of value `k.5` at `tx`:
/// (cell id, tx, bytes).
fn cells(h: &str, from: u32, n: u32, tx: &str) -> Vec<(String, String, Vec<u8>)> {
    (from..from + n)
        .map(|k| {
            let c = cell_of(h, k);
            (c.id(), tx.to_string(), slice_receipt(&c, &format!("{k}.5"), tx, tx))
        })
        .collect()
}

/// The cell writes of `items`, each with its version.
fn writes(items: &[(String, String, Vec<u8>)]) -> Vec<CellWrite<'_>> {
    items.iter().map(|(id, tx, bytes)| CellWrite::new(bytes, Some((id.as_str(), tx.as_str())))).collect()
}

/// The trait's default `put_cells` (store 0.8.0, lib.rs), written out: the reference the override is held to.
fn default_put_cells(s: &dyn Store, items: &[CellWrite<'_>]) -> Result<Vec<String>, Error> {
    items
        .iter()
        .map(|w| {
            let hash = s.put_receipt(w.receipt)?;
            if let Some((cell_id, tx)) = w.version {
                s.put_version(cell_id, tx, &hash)?;
            }
            Ok(hash)
        })
        .collect()
}

/// The store with the descriptor of `f` held: (store, its hash).
fn setup(db: &TestDb) -> (TStore, String) {
    let s = slice_store(db);
    let h = s.put_descriptor(&descriptor()).unwrap();
    (s, h)
}

/// What a store holds, read on a raw connection: the receipts (by hash) and the versions in insertion order.
fn contents(db: &TestDb) -> (Vec<Vec<String>>, Vec<Vec<String>>) {
    (
        db.texts("SELECT hash FROM receipts ORDER BY hash"),
        db.texts("SELECT cell_id, tx, receipt_hash FROM versions ORDER BY seq"),
    )
}

fn counts(db: &TestDb) -> Vec<i64> {
    TABLES.iter().map(|t| db.count(t)).collect()
}

// ---- One transaction a call ---------------------------------------------------------------------------------------

/// The commit records of a SQLite write-ahead log, from its start to the first frame of another generation (salt):
/// one per committed write transaction. With `synchronous = FULL` (the store's default) each is one sync of the log.
fn wal_commits(db_path: &Path) -> usize {
    let (_, commits) = wal_frames(db_path);
    commits
}

/// (frames, commit frames) of the log's current generation.
fn wal_frames(db_path: &Path) -> (usize, usize) {
    let mut wal = db_path.as_os_str().to_owned();
    wal.push("-wal");
    let Ok(bytes) = std::fs::read(PathBuf::from(wal)) else { return (0, 0) };
    if bytes.len() < 32 {
        return (0, 0);
    }
    let be = |b: &[u8]| u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let page = be(&bytes[8..12]) as usize;
    let (salt1, salt2) = (&bytes[16..20], &bytes[20..24]);
    let (mut at, mut frames, mut commits) = (32, 0, 0);
    while at + 24 + page <= bytes.len() {
        let frame = &bytes[at..at + 24];
        if &frame[8..12] != salt1 || &frame[12..16] != salt2 {
            break;
        }
        frames += 1;
        if be(&frame[4..8]) != 0 {
            commits += 1;
        }
        at += 24 + page;
    }
    (frames, commits)
}

/// Empties the log (a TRUNCATE checkpoint on a raw connection), so that what follows is counted from zero.
fn truncate_wal(path: &Path) {
    let c = rusqlite::Connection::open(path).unwrap();
    c.busy_timeout(Duration::from_secs(30)).unwrap();
    let (busy, _, _): (i64, i64, i64) =
        c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    assert_eq!(busy, 0, "the checkpoint ran");
    assert_eq!(wal_commits(path), 0, "the log is empty");
}

#[test]
fn sqlite_one_put_cells_call_is_one_commit_of_the_log() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    let path = db.lite().path.clone();
    // The counter works: 20 cells by the default's loop are at least 20 commits (two a cell).
    truncate_wal(&path);
    let control = cells(&h, 0, 20, &day(2));
    default_put_cells(&*s, &writes(&control)).unwrap();
    let unbatched = wal_commits(&path);
    assert!(unbatched >= 20, "the default's loop, a commit a put: {unbatched}");
    // One call of 1,000 cells (http 0.7.0's CHUNK): one commit.
    truncate_wal(&path);
    let call = cells(&h, 100, 1_000, &day(2));
    let hashes = s.put_cells(&writes(&call)).unwrap();
    assert_eq!(hashes.len(), 1_000);
    assert_eq!(wal_commits(&path), 1, "one commit for the whole call");
    assert_eq!(db.count("versions"), 1_020);
    // Three calls: three commits.
    truncate_wal(&path);
    for k in 0..3 {
        s.put_cells(&writes(&cells(&h, 5_000 + k * 10, 10, &day(2)))).unwrap();
    }
    assert_eq!(wal_commits(&path), 3, "a commit a call");
}

/// With `durable(false)` a call still commits once, and its writes are kept.
#[test]
fn sqlite_one_call_on_a_store_that_is_not_durable_is_one_commit_too() {
    let db = TestDb::migrated(Backend::Sqlite);
    let s = db.lite().store_with(SqliteOptions::new().durable(false));
    put_vector_keys(&s, &vector("receipt/stored-number"));
    s.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
    let h = s.put_descriptor(&descriptor()).unwrap();
    truncate_wal(&db.lite().path);
    s.put_cells(&writes(&cells(&h, 0, 50, &day(2)))).unwrap();
    assert_eq!(wal_commits(&db.lite().path), 1);
    drop(s);
    let again = SqliteStore::open(&db.lite().path).unwrap();
    assert_eq!(again.latest(&cell_of(&h, 49).id()).unwrap().map(|v| v.tx), Some(day(2)));
}

#[test]
fn pg_one_put_cells_call_is_one_transaction() {
    // PostgreSQL keeps its own put_cells (0.4.3): one transaction a call. Pinned, not changed.
    let db = TestDb::migrated(Backend::Pg);
    let (s, h) = setup(&db);
    let items = cells(&h, 0, 100, &day(2));
    let hashes = s.put_cells(&writes(&items)).unwrap();
    let list = |xs: &[String]| xs.iter().map(|x| format!("'{x}'")).collect::<Vec<_>>().join(",");
    let ids: Vec<String> = items.iter().map(|(id, _, _)| id.clone()).collect();
    let n = db.int(&format!(
        "SELECT count(DISTINCT x)::bigint FROM (
           SELECT xmin::text AS x FROM receipts WHERE hash IN ({})
           UNION ALL SELECT xmin::text FROM versions WHERE cell_id IN ({})) t",
        list(&hashes),
        list(&ids)
    ));
    assert_eq!(n, 1, "every row of the call written by one transaction");
}

// ---- The default's results ----------------------------------------------------------------------------------------

/// Two stores, the same setup: `a` takes the store's put_cells, `b` the default's loop.
fn pair() -> (TestDb, TStore, TestDb, TStore, String) {
    let (da, db_) = (TestDb::migrated(Backend::Sqlite), TestDb::migrated(Backend::Sqlite));
    let (a, h) = setup(&da);
    let (b, hb) = setup(&db_);
    assert_eq!(h, hb);
    (da, a, db_, b, h)
}

#[test]
fn sqlite_a_call_gives_the_defaults_hashes_and_rows() {
    let (da, a, db_, b, h) = pair();
    let mut items = cells(&h, 0, 30, &day(2));
    // A second version of cell 3 later in the same call (its checks read the call's own first version), and a
    // receipt put twice: once with a version, once without.
    let c3 = cell_of(&h, 3);
    items.push((c3.id(), day(4), slice_receipt(&c3, "99", &day(4), &day(4))));
    let mut ws = writes(&items);
    ws.push(CellWrite::new(&items[7].2, None));
    let ha = a.put_cells(&ws).unwrap();
    let hb = default_put_cells(&*b, &ws).unwrap();
    assert_eq!(ha, hb, "the same hashes, in item order");
    assert_eq!(contents(&da), contents(&db_), "the same receipts and versions, in the same order");
    assert_eq!(counts(&da), counts(&db_));
    assert_eq!(a.latest(&c3.id()).unwrap().map(|v| v.tx), Some(day(4)));
    assert_eq!(a.versions(&c3.id(), &day(1), &day(5)).unwrap().len(), 2);
}

/// Cells 0..10 of one call; cell 5 fails as `spoil_store` and `spoil_item` make it fail. The store and the default's loop give the same
/// error; cells 0..5 are kept, 6..10 are not written (the call stops, as the default's loop does), and cell 5 leaves
/// nothing of itself. `receipt_left` is whether the default's loop keeps cell 5's receipt (its version failed).
fn failing_cell_in_the_middle(
    spoil_store: impl Fn(&TStore, &str),
    spoil_item: impl Fn(&mut (String, String, Vec<u8>)),
    receipt_left: bool,
    check: impl Fn(&Error),
) {
    let (da, a, db_, b, h) = pair();
    let mut items = cells(&h, 0, 10, &day(2));
    spoil_store(&a, &h);
    spoil_store(&b, &h);
    spoil_item(&mut items[5]);
    let before = counts(&da);
    let ws = writes(&items);
    let ea = a.put_cells(&ws).expect_err("cell 5 fails");
    let eb = default_put_cells(&*b, &ws).expect_err("cell 5 fails by the default's loop too");
    check(&ea);
    assert_eq!(ea.to_string(), eb.to_string(), "the default's error");
    // Cells 0..5 kept, 5..10 not written.
    for (k, (id, _, _)) in items.iter().enumerate() {
        let v = a.latest(id).unwrap().filter(|v| v.tx == day(2));
        assert_eq!(v.is_some(), k < 5, "cell {k}: kept before the failing cell, nothing from it on: {v:?}");
    }
    let after = counts(&da);
    assert_eq!(after[1] - before[1], 5, "five versions: {before:?} -> {after:?}");
    // Nothing of cell 5: its receipt is not stored here (the default's loop keeps it when only its version failed).
    let failed = Receipt::from_json(&items[5].2).ok().map(|r| r.hash().to_string());
    if let Some(fh) = &failed {
        assert!(a.receipt(fh).is_none(), "the failing cell leaves nothing of itself: its receipt {fh}");
        assert_eq!(b.receipt(fh).is_some(), receipt_left, "the default's loop, for the record");
    }
    let (ra, va) = contents(&da);
    let (mut rb, vb) = contents(&db_);
    assert_eq!(va, vb, "the same versions as the default's loop");
    if let (true, Some(fh)) = (receipt_left, &failed) {
        rb.retain(|r| r[0] != *fh);
    }
    assert_eq!(ra, rb, "the same receipts as the default's loop, but the failing cell's");
    // The store goes on: the rest, in a new call.
    let rest: Vec<_> = items[6..].to_vec();
    a.put_cells(&writes(&rest)).unwrap();
    assert_eq!(da.count("versions") - before[1], 9);
}

#[test]
fn sqlite_a_cell_whose_receipt_fails_stops_the_call_as_the_default_does() {
    // A receipt that does not verify (its value changed after signing).
    failing_cell_in_the_middle(
        |_, _| {},
        |item| {
            let good = String::from_utf8(jcs(&item.2)).unwrap();
            let bad = good.replacen("\"5.5\"", "\"6.5\"", 1);
            assert_ne!(bad, good, "the value is changed: {good}");
            item.2 = bad.into_bytes();
        },
        false,
        |e| assert!(!matches!(e, Error::NotLater { .. }), "{e:?}"),
    );
}

#[test]
fn sqlite_a_cell_whose_version_fails_leaves_nothing_of_itself_not_even_its_receipt() {
    // The cell already has a version at day 3: one at day 2 is not later. Its receipt stores; its version fails.
    failing_cell_in_the_middle(
        |s, h| {
            let c = cell_of(h, 5);
            let later = slice_receipt(&c, "99", &day(3), &day(3));
            let rh = s.put_receipt(&later).unwrap();
            s.put_version(&c.id(), &day(3), &rh).unwrap();
        },
        |_| {},
        true,
        |e| assert!(matches!(e, Error::NotLater { .. }), "{e:?}"),
    );
}

// ---- Other processes: whole calls, durability, crash safety -------------------------------------------------------

const CHILD_DB: &str = "DM_PUT_CELLS_DB";
const CHILD_HASH: &str = "DM_PUT_CELLS_HASH";
const CHILD_FROM: &str = "DM_PUT_CELLS_FROM";
const CHILD_N: &str = "DM_PUT_CELLS_N";

/// The reader process: counts receipts and versions in one read, as fast as it can, until the stop file appears;
/// writes every distinct pair seen. A no-op in an ordinary run.
#[test]
fn put_cells_child_reader() {
    let (Ok(path), Err(_)) = (std::env::var(CHILD_DB), std::env::var(CHILD_HASH)) else { return };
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

/// The writer process: one `put_cells` call of `N` cells (k = FROM..FROM+N) on the store at `DB`; writes `calling`
/// before it and `returned` after it, then waits to be killed. A no-op in an ordinary run.
#[test]
fn put_cells_child_writer() {
    let (Ok(path), Ok(h)) = (std::env::var(CHILD_DB), std::env::var(CHILD_HASH)) else { return };
    let from: u32 = std::env::var(CHILD_FROM).unwrap().parse().unwrap();
    let n: u32 = std::env::var(CHILD_N).unwrap().parse().unwrap();
    let path = PathBuf::from(path);
    let dir = path.parent().unwrap().to_path_buf();
    let s = SqliteStore::open(&path).unwrap();
    let items = cells(&h, from, n, &day(2));
    let ws = writes(&items);
    std::fs::write(dir.join("calling"), "").unwrap();
    s.put_cells(&ws).unwrap();
    std::fs::write(dir.join("returned"), "").unwrap();
    std::thread::sleep(Duration::from_secs(600));
}

fn spawn(test: &str, envs: &[(&str, String)]) -> std::process::Child {
    let mut c = Command::new(std::env::current_exe().unwrap());
    c.args(["--exact", test, "--nocapture", "--test-threads=1"]);
    for (k, v) in envs {
        c.env(k, v);
    }
    c.spawn().unwrap()
}

fn wait_for(file: &Path, child: &mut std::process::Child, what: &str) {
    let t = Instant::now();
    while !file.exists() {
        if let Some(status) = child.try_wait().unwrap() {
            panic!("{what}: the child ended ({status}) first");
        }
        assert!(t.elapsed() < Duration::from_secs(120), "{what} within two minutes");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn sqlite_a_reader_in_another_process_sees_whole_calls_only() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    let base = db.count("versions");
    let dir = db.lite().dir.clone();
    let mut child = spawn("put_cells_child_reader", &[(CHILD_DB, db.lite().path.display().to_string())]);
    wait_for(&dir.join("reader-ready"), &mut child, "the reader started");
    for round in 0..5u32 {
        s.put_cells(&writes(&cells(&h, round * 200, 200, &day(2)))).unwrap();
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
    assert!(seen.iter().any(|(_, v)| *v == base + 1_000), "the reader saw the end ({} states)", seen.len());
    let partial: Vec<&(i64, i64)> = seen.iter().filter(|(r, v)| r != v || (v - base) % 200 != 0).collect();
    assert!(
        partial.is_empty(),
        "whole calls only, receipts with their versions: {} of {} states are not, the first {:?}",
        partial.len(),
        seen.len(),
        &partial[..partial.len().min(5)]
    );
}

/// The planner's added test (2026-12-13-04): the call is durable when it returns. The writer is killed (SIGKILL)
/// straight after `put_cells` returns; the whole call is there, and reads back. (A process kill keeps what the
/// operating system was handed; this pins that the call has committed before it returns, not a power cut.)
#[test]
fn sqlite_a_call_is_durable_when_it_returns_a_kill_straight_after_loses_nothing() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    drop(s);
    let dir = db.lite().dir.clone();
    let base = db.count("versions");
    let mut child = spawn(
        "put_cells_child_writer",
        &[
            (CHILD_DB, db.lite().path.display().to_string()),
            (CHILD_HASH, h.clone()),
            (CHILD_FROM, "0".into()),
            (CHILD_N, "1000".into()),
        ],
    );
    wait_for(&dir.join("returned"), &mut child, "the call returned");
    child.kill().unwrap();
    let status = child.wait().unwrap();
    assert!(!status.success(), "killed: {status}");
    let again = SqliteStore::open(&db.lite().path).unwrap();
    assert_eq!(db.count("versions") - base, 1_000, "the whole call");
    assert_eq!(db.count("receipts"), db.count("versions"));
    for (id, _, bytes) in cells(&h, 0, 1_000, &day(2)) {
        let v = again.latest(&id).unwrap().expect("a version of every cell of the call");
        assert_eq!(again.receipt(&v.receipt_hash).as_deref(), Some(&jcs(&bytes)[..]));
    }
}

/// A writer killed (SIGKILL) during its call leaves nothing of that call. The kill comes once the call has written
/// into the log without a commit (a large call spills pages to the log mid-transaction), or after 1.5 s; a call that
/// returned before the kill is tried again, larger.
#[test]
fn sqlite_a_kill_mid_call_leaves_nothing_of_that_call() {
    let db = TestDb::migrated(Backend::Sqlite);
    let (s, h) = setup(&db);
    drop(s);
    let dir = db.lite().dir.clone();
    let path = db.lite().path.clone();
    let mut base = (db.count("receipts"), db.count("versions"));
    let mut n = 5_000u32;
    for attempt in 0..3 {
        for f in ["calling", "returned"] {
            let _ = std::fs::remove_file(dir.join(f));
        }
        truncate_wal(&path);
        let mut child = spawn(
            "put_cells_child_writer",
            &[
                (CHILD_DB, path.display().to_string()),
                (CHILD_HASH, h.clone()),
                (CHILD_FROM, (attempt * 100_000).to_string()),
                (CHILD_N, n.to_string()),
            ],
        );
        wait_for(&dir.join("calling"), &mut child, "the call started");
        let t = Instant::now();
        loop {
            let (frames, _) = wal_frames(&path);
            if frames > 256 || t.elapsed() > Duration::from_millis(1_500) || dir.join("returned").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let returned = dir.join("returned").exists();
        child.kill().unwrap();
        let _ = child.wait();
        let now = (db.count("receipts"), db.count("versions"));
        if returned {
            assert_eq!(now.1 - base.1, n as i64, "a call that returned is whole");
            base = now;
            n *= 4;
            continue;
        }
        assert!(
            now == base || now.1 - base.1 == n as i64,
            "nothing of the killed call, or (killed between its commit and its marker) all of it: {base:?} -> {now:?}"
        );
        assert_eq!(now, base, "killed mid-call: nothing of that call ({n} cells)");
        // The store opens and goes on.
        let again = SqliteStore::open(&path).unwrap();
        again.put_cells(&writes(&cells(&h, 900_000, 10, &day(2)))).unwrap();
        assert_eq!(db.count("versions") - base.1, 10);
        return;
    }
    panic!("every call returned before the kill: nothing was killed mid-call");
}
