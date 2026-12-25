//! Store, a migration that stops trusting lineage checks written by earlier releases (track 1, 25 Dec; test writer's,
//! written before the migration exists). Design (the coordinator's, as the implementer relayed it): `computed_checks` gets
//! a column with the writer's version, default 0, so every row there already, and every row an old process writes later,
//! carries 0. The store writes the current number and hands out only rows that carry it. No name is fixed: the tests go
//! through the Store trait (`held_check`, `put_computed_checked`, `put_check_if_absent`, `record_checked`) and use raw SQL
//! only to make old rows, with an INSERT that names the columns 0.8.2 names (the new column is left out, so it defaults to 0).
//! Both backends.
//!
//! "0.8.2's schema" is the first 22 migrations on PostgreSQL and the first 18 on SQLite; "before computed_checks existed" the
//! first 20 and 16. The migration under test is the next one on each (23 and 19).
//!
//! 1. a store at 0.8.2's schema with three checks (one right, one stuck: born after a version it did not read, one over a value
//!    signed ahead), migrated: receipts and computed versions unchanged, byte for byte; `held_check` gives each version with
//!    NO check (the rows stay);
//! 2. `put_check_if_absent` and `put_computed_checked` over an old row: the new check takes its place and is handed out; over
//!    a current row `put_check_if_absent` changes nothing;
//! 3. after the migration a row written the old way (without the new column): not handed out;
//! 4. `record_checked` on an old row does not make it trusted;
//! 5. migrating twice changes nothing the second time;
//! 6. a store from before `computed_checks` existed migrates and works;
//! 7. an old process's `record_checked` is an UPDATE of the row; on a CURRENT row it moves the check by the old rules and
//!    leaves the writer's mark: the row falls out of trust; `put_check_if_absent` then replaces it; the present store's own
//!    `record_checked` on a current row leaves it handed out, moved.

#[macro_use]
mod common;

use common::*;
use datumesh_core::Receipt;
use datumesh_store::{migrate, CheckRow, Lineage, SqliteOptions, Version};

const OLD_PG: usize = 22;
const OLD_SQLITE: usize = 18;
const NO_CHECKS_PG: usize = 20;
const NO_CHECKS_SQLITE: usize = 16;
const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const G: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

fn lineage(fns: &[&str], licences: &[&str]) -> Lineage {
    Lineage {
        fns: fns.iter().map(|s| s.to_string()).collect(),
        names: vec!["slices.example.org/f".to_string()],
        name_fns: vec![fns.first().copied().unwrap_or("").to_string()],
        hosts: vec![SLICE_HOST.to_string()],
        input_licences: licences.iter().map(|s| s.to_string()).collect(),
    }
}

/// A database at the first `n_pg` / `n_sqlite` migrations, bookkeeping included.
fn at_schema(b: Backend, n_pg: usize, n_sqlite: usize) -> TestDb {
    let db = TestDb::empty(b);
    let old: Vec<&migrate::Migration> = match b {
        Backend::Pg => migrate::MIGRATIONS[..n_pg].iter().collect(),
        Backend::Sqlite => migrate::sqlite::MIGRATIONS[..n_sqlite].iter().collect(),
    };
    db.exec(db.pick(
        "CREATE TABLE IF NOT EXISTS datumesh_schema_migrations (version integer PRIMARY KEY, name text NOT NULL, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())",
        "CREATE TABLE IF NOT EXISTS datumesh_schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, checksum TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))) STRICT",
    ))
    .unwrap();
    for m in &old {
        db.exec(m.sql).unwrap();
        db.exec(&format!(
            "INSERT INTO datumesh_schema_migrations (version, name, checksum) VALUES ({}, '{}', '{}')",
            m.version,
            m.name,
            m.checksum()
        ))
        .unwrap();
    }
    db
}

/// Applies every migration not applied yet; the versions it applied.
fn migrate_all(db: &TestDb) -> Vec<u32> {
    match db.backend {
        Backend::Pg => migrate::apply(&db.pg().bare_store()).unwrap(),
        Backend::Sqlite => migrate::sqlite::apply(&db.lite().store_with(SqliteOptions::new())).unwrap(),
    }
}

/// An old check row, as 0.8.2 wrote it: the columns 0.8.2 names only.
fn old_check_row(db: &TestDb, cell: &str, tx: &str, rh: &str, born: (i64, &str), checked: (i64, &str)) {
    let (pg_arr, lite_arr) = (|s: &str| format!("ARRAY['{s}']::text[]"), |s: &str| format!("'{s}'"));
    let cols = "cell_id, tx, asof, receipt_hash, fns, names, name_fns, hosts, input_licences, born_seq, born_recorded, checked_seq, checked_recorded";
    let tail = |a: &dyn Fn(&str) -> String| {
        format!(
            "'{cell}', '{tx}', '{tx}', '{rh}', {}, {}, {}, {}, {}, {}, '{}', {}, '{}'",
            a(F),
            a("slices.example.org/f"),
            a(F),
            a(SLICE_HOST),
            a("CC-BY-4.0"),
            born.0,
            born.1,
            checked.0,
            checked.1
        )
    };
    let sql = match db.backend {
        Backend::Pg => format!("INSERT INTO computed_checks ({cols}) VALUES ({})", tail(&pg_arr)),
        Backend::Sqlite => format!("INSERT INTO computed_checks ({cols}) VALUES ({})", tail(&lite_arr)),
    };
    db.exec(&sql).unwrap();
}

fn hexcol(db: &TestDb) -> &'static str {
    db.pick("encode(bytes, 'hex')", "hex(bytes)")
}

/// Receipts and computed versions as stored, byte for byte, in order.
fn snapshot(db: &TestDb) -> Vec<Vec<String>> {
    let mut v = db.texts(&format!("SELECT hash || '|' || {} FROM receipts ORDER BY 1", hexcol(db)));
    v.extend(
        db.texts("SELECT cell_id || '|' || tx || '|' || asof || '|' || receipt_hash FROM computed_versions ORDER BY 1"),
    );
    v
}

/// A world with one input receipt and computed receipts of one cell at days 2..: the versions are written with
/// `put_computed` (no check) through the store of whatever schema `db` has.
struct W {
    db: TestDb,
    s: TStore,
    cell: String,
    hashes: Vec<(u32, String)>,
}

impl W {
    fn new(db: TestDb, days: &[u32]) -> W {
        let s = db.bare_store();
        put_vector_keys(&s, &vector("receipt/stored-number"));
        let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
        let cell = Receipt::from_json(&lineage_with(&[&input], "110", &day(2), &day(2))).unwrap().cell().id();
        let mut hashes = Vec::new();
        for &d in days {
            let h = s.put_receipt(&lineage_with(&[&input], &format!("{}", 100 + d), &day(d), &day(d))).unwrap();
            s.put_computed(&cell, &day(d), &h).unwrap();
            hashes.push((d, h));
        }
        W { db, s, cell, hashes }
    }

    fn rh(&self, d: u32) -> &str {
        &self.hashes.iter().find(|h| h.0 == d).unwrap().1
    }

    fn held(&self, d: u32) -> (Version, Option<CheckRow>) {
        self.s.held_check(&self.cell, &day(d)).unwrap().unwrap_or_else(|| panic!("a version at day {d}"))
    }

    /// Three old checks: day 2 right, day 3 stuck (born far above what it read), day 4 over a value signed ahead.
    fn old_checks(&self) {
        old_check_row(&self.db, &self.cell, &day(2), self.rh(2), (1, &day(2)), (1, &day(2)));
        old_check_row(&self.db, &self.cell, &day(3), self.rh(3), (50, &day(3)), (50, &day(3)));
        old_check_row(&self.db, &self.cell, &day(4), self.rh(4), (3, &day(4)), (3, &day(9)));
    }
}

fn old_world(b: Backend) -> W {
    let w = W::new(at_schema(b, OLD_PG, OLD_SQLITE), &[2, 3, 4]);
    w.old_checks();
    assert_eq!(w.db.count("computed_checks"), 3, "setup: three old checks");
    w
}

fn applied_after(b: Backend, applied: &[u32]) {
    let first = match b {
        Backend::Pg => OLD_PG as u32 + 1,
        Backend::Sqlite => OLD_SQLITE as u32 + 1,
    };
    assert_eq!(applied.first().copied(), Some(first), "the migration under test is the next one: {applied:?}");
}

/// 1. Migrated: receipts and computed versions unchanged byte for byte; `held_check` gives each version with no check.
fn old_checks_are_not_handed_out_after_the_migration(b: Backend) {
    let w = old_world(b);
    let before = snapshot(&w.db);
    // Not through held_check: the new store reads the new column, and every release needs its migrations first.
    assert_eq!(w.db.count("computed_checks"), 3, "setup: the three old rows");
    applied_after(b, &migrate_all(&w.db));
    assert_eq!(snapshot(&w.db), before, "receipts and computed versions are unchanged");
    for d in [2, 3, 4] {
        let (v, c) = w.held(d);
        assert_eq!(v.receipt_hash, w.rh(d), "the version at day {d}");
        assert_eq!(c, None, "day {d}: an old check is not handed out");
    }
}

/// 2. Over an old row the new check takes its place and is handed out; over a current row `put_check_if_absent` changes
///    nothing.
fn a_new_check_takes_the_place_of_an_old_one_and_a_current_one_is_kept(b: Backend) {
    let w = old_world(b);
    migrate_all(&w.db);
    let (l2, l3, l5) = (lineage(&[F], &["CC0-1.0"]), lineage(&[G], &[]), lineage(&[F, G], &["CC-BY-4.0"]));
    // put_check_if_absent over the old row of day 2.
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &l2, (7, &day(5))).unwrap();
    let c = w.held(2).1.expect("the new check is handed out");
    assert_eq!((c.lineage.clone(), c.born_seq, c.checked_seq), (l2.clone(), 7, 7));
    // put_computed_checked over the old row of day 3 (the version exists: the same receipt).
    w.s.put_computed_checked(&w.cell, &day(3), w.rh(3), &l3, (8, &day(6))).unwrap();
    let c = w.held(3).1.expect("the new check is handed out");
    assert_eq!((c.lineage.clone(), c.born_seq, c.born_recorded.as_str()), (l3, 8, day(6).as_str()));
    assert_eq!(w.db.count("computed_checks"), 3, "the new check took the old row's place: one row for each version");
    // A current row: put_check_if_absent leaves it as it is, whatever it is brought.
    let before = w.held(2).1;
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &l5, (99, &day(9))).unwrap();
    assert_eq!(w.held(2).1, before, "a current check is left as it is");
    // The version with the third old row is still not handed out.
    assert_eq!(w.held(4).1, None);
}

/// 3. After the migration a row written the old way (without the new column): not handed out.
fn a_row_written_the_old_way_after_the_migration_is_not_handed_out(b: Backend) {
    let w = old_world(b);
    migrate_all(&w.db);
    let input = w.s.put_receipt(&stored_number_at("1.2", &day(1))).unwrap();
    let h6 = w.s.put_receipt(&lineage_with(&[&input], "106", &day(6), &day(6))).unwrap();
    w.s.put_computed(&w.cell, &day(6), &h6).unwrap();
    // An old process writes its check: the columns 0.8.2 names.
    old_check_row(&w.db, &w.cell, &day(6), &h6, (4, &day(6)), (4, &day(6)));
    assert_eq!(w.db.count("computed_checks"), 4);
    let (v, c) = w.s.held_check(&w.cell, &day(6)).unwrap().unwrap();
    assert_eq!(v.receipt_hash, h6);
    assert_eq!(c, None, "a row written the old way is not handed out");
}

/// 4. `record_checked` on an old row does not make it trusted.
fn record_checked_does_not_make_an_old_row_trusted(b: Backend) {
    let w = old_world(b);
    migrate_all(&w.db);
    w.s.record_checked(&w.cell, &day(2), &day(2), 20, &day(7)).unwrap();
    assert_eq!(w.held(2).1, None, "moved by record_checked, still not handed out");
    assert_eq!(w.held(3).1, None);
}

/// 5. Migrating twice changes nothing the second time.
fn migrating_twice_changes_nothing(b: Backend) {
    let w = old_world(b);
    applied_after(b, &migrate_all(&w.db));
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &lineage(&[F], &[]), (7, &day(5))).unwrap();
    let (snap, checks, held) = (snapshot(&w.db), w.db.count("computed_checks"), (w.held(2), w.held(3)));
    assert_eq!(migrate_all(&w.db), Vec::<u32>::new(), "nothing left to apply");
    assert_eq!(snapshot(&w.db), snap);
    assert_eq!(w.db.count("computed_checks"), checks);
    assert_eq!((w.held(2), w.held(3)), held, "the new check is still handed out, the old row still not");
}

/// 6. A store from before `computed_checks` existed migrates and works.
fn a_store_from_before_computed_checks_migrates_and_works(b: Backend) {
    let w = W::new(at_schema(b, NO_CHECKS_PG, NO_CHECKS_SQLITE), &[2, 3]);
    let before = snapshot(&w.db);
    let applied = migrate_all(&w.db);
    let first = match b {
        Backend::Pg => NO_CHECKS_PG as u32 + 1,
        Backend::Sqlite => NO_CHECKS_SQLITE as u32 + 1,
    };
    assert_eq!(applied.first().copied(), Some(first), "{applied:?}");
    assert_eq!(snapshot(&w.db), before, "versions and receipts unchanged");
    assert_eq!(w.held(2).1, None, "a version with no check");
    let l = lineage(&[F], &["CC-BY-4.0"]);
    w.s.put_computed_checked(
        &w.cell,
        &day(4),
        &w.s.put_receipt(&lineage_with(&[&w.db_input()], "104", &day(4), &day(4))).unwrap(),
        &l,
        (3, &day(4)),
    )
    .unwrap();
    assert_eq!(w.held(4).1.expect("the new store hands out its checks").lineage, l);
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &l, (3, &day(4))).unwrap();
    assert_eq!(w.held(2).1.expect("a check made after the migration").lineage, l);
}

impl W {
    /// The hash of the input receipt the world's computed receipts cite (stored first, by `new`).
    fn db_input(&self) -> String {
        Receipt::from_json(&self.s.receipt(self.rh(2)).unwrap()).unwrap().inputs()[0].clone()
    }
}

/// 7. An old process's `record_checked` is an UPDATE of the row (its statement: `checked_seq`, `checked_recorded` of the key).
///    The writer column holds a mark, "1 <checked_seq> <checked_recorded>", and the store trusts a row only while the mark says
///    what those two columns say; an old UPDATE moves the two and leaves the mark, so the row falls out of trust. Then
///    `put_check_if_absent` replaces that row and it is handed out again; and the present store's own `record_checked` on a
///    current row leaves it handed out, at the moved point.
fn an_old_process_record_checked_on_a_current_row_makes_it_untrusted(b: Backend) {
    let w = old_world(b);
    migrate_all(&w.db);
    let l = lineage(&[F], &["CC-BY-4.0"]);
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &l, (7, &day(5))).unwrap();
    let before = w.held(2).1.expect("a current check");
    assert_eq!((before.checked_seq, before.checked_recorded.as_str()), (7, day(5).as_str()));
    // The present store's own record_checked on a current row: still handed out, at the moved point.
    w.s.record_checked(&w.cell, &day(2), &day(2), 12, &day(6)).unwrap();
    let own = w.held(2).1.expect("the present store's own record_checked leaves the row handed out");
    assert_eq!((own.checked_seq, own.checked_recorded.as_str(), own.lineage.clone()), (12, day(6).as_str(), l.clone()));
    // The old statement, as 0.8.2's record_checked runs it: it names no writer column.
    let sql = format!(
        "UPDATE computed_checks SET checked_seq = 40, checked_recorded = '{}' WHERE cell_id = '{}' AND tx = '{}' AND asof = '{}'",
        day(8),
        w.cell,
        day(2),
        day(2)
    );
    w.db.exec(&sql).unwrap();
    assert_eq!(w.held(2).1, None, "the old process moved the check and left the mark: the row is no longer handed out");
    // A new check replaces that row and is handed out again.
    let l2 = lineage(&[G], &["CC0-1.0"]);
    w.s.put_check_if_absent(&w.cell, &day(2), &day(2), w.rh(2), &l2, (30, &day(9))).unwrap();
    let again = w.held(2).1.expect("replaced, and handed out again");
    assert_eq!((again.lineage, again.born_seq, again.checked_seq), (l2, 30, 30));
    assert_eq!(w.db.count("computed_checks"), 3, "one row for each version");
}

backends!(
    old_checks_are_not_handed_out_after_the_migration,
    a_new_check_takes_the_place_of_an_old_one_and_a_current_one_is_kept,
    a_row_written_the_old_way_after_the_migration_is_not_handed_out,
    record_checked_does_not_make_an_old_row_trusted,
    migrating_twice_changes_nothing,
    a_store_from_before_computed_checks_migrates_and_works,
    an_old_process_record_checked_on_a_current_row_makes_it_untrusted,
);
