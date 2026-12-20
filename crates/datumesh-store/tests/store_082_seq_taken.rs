//! Store 0.8.2, `Store::seq_taken` (test writer's; written before the method exists, so this file does not compile
//! until the trait gains it: that is the expected red).
//!
//! ```text
//! /// The highest order number taken so far, by a committed version or by one still being written (a number taken
//! /// by a transaction that later rolled back counts too). `None` when this store cannot tell.
//! fn seq_taken(&self) -> Result<Option<i64>> { Ok(None) }
//! ```
//!
//! Why: on PostgreSQL `seq_horizon` reads 0 ("unknown") while ANY transaction that has written is open, also one that
//! writes no version (`put_computed_checked`, `put_check_if_absent`: `computed_versions` and `computed_checks` take no
//! order number). A follower of the database (datumesh-http 0.7.1) then clears its memory. `seq_taken` reads the
//! sequence `versions_seq` (drawn only by the BEFORE INSERT trigger on `versions`), whose last value is visible at
//! once, outside any transaction: when it has not moved past what the follower has seen, no version was written.
//!
//! Pinned:
//! * PostgreSQL, a version writer open: the horizon is 0 and `seq_taken` is the writer's number or above;
//! * PostgreSQL, a writer open that takes no number (the statements of `put_computed_checked`; of
//!   `put_check_if_absent`): the horizon is 0 and `seq_taken` is what the horizon read before it opened;
//! * both backends, nothing open: `seq_taken == Some(seq_horizon)`;
//! * PostgreSQL, a number taken by a transaction that rolled back still counts.

#[macro_use]
mod common;

use common::*;
use datumesh_core::{Receipt, Type};
use datumesh_store::Lineage;

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

/// A world: stored function `f` with one member at day 1 (a version, so a number is taken), and one computed
/// receipt (cell `cell`, receipt `rh`, tx = asof = day 2) stored but not yet written as a computed version.
struct World {
    db: TestDb,
    s: TStore,
    f: String,
    cell: String,
    rh: String,
    lineage: Lineage,
}

fn kcell(h: &str, k: u32) -> datumesh_core::Cell {
    slice_cell("f", h, &[("k", sc(Type::Number, &k.to_string()))])
}

impl World {
    fn new(b: Backend) -> World {
        let db = TestDb::migrated(b);
        let s = db.store();
        s.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
        let f = s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "f")).unwrap();
        put_member(&s, &kcell(&f, 1), "1", &day(1), &day(1));
        let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
        let bytes = lineage_with(&[&input], "110", &day(2), &day(2));
        let cell = Receipt::from_json(&bytes).unwrap().cell().id();
        let rh = s.put_receipt(&bytes).unwrap();
        let lineage = Lineage {
            fns: vec![f.clone()],
            names: vec![],
            name_fns: vec![],
            hosts: vec![SLICE_HOST.to_string()],
            input_licences: vec!["CC0-1.0".to_string()],
        };
        World { db, s, f, cell, rh, lineage }
    }

    fn horizon(&self) -> i64 {
        self.s.seq_horizon().unwrap()
    }

    fn taken(&self) -> Option<i64> {
        self.s.seq_taken().unwrap_or_else(|e| panic!("seq_taken: {e:?}"))
    }

    /// An open transaction on a connection of its own that has written a version of a new member of `f` (a number
    /// taken, uncommitted); returns the client (the transaction is open) and the number.
    fn open_version_writer(&self) -> (postgres_client::Client, i64) {
        let c6 = kcell(&self.f, 6);
        let rh = self.s.put_receipt(&slice_receipt(&c6, "6", &day(5), &day(5))).unwrap();
        let mut open = self.db.pg().client();
        open.batch_execute("BEGIN").unwrap();
        let seq: i64 = open
            .query_one(
                "INSERT INTO versions (cell_id, tx, tx_at, receipt_hash) VALUES ($1, $2, $2::text::timestamptz, $3) RETURNING seq",
                &[&c6.id(), &day(5), &rh],
            )
            .unwrap()
            .get(0);
        (open, seq)
    }

    /// The statements `put_computed_checked` runs in its one transaction (the computed version, then its check, no
    /// commit), on a connection of its own.
    fn open_computed_writer(&self) -> postgres_client::Client {
        let mut open = self.db.pg().client();
        open.batch_execute("BEGIN").unwrap();
        self.write_computed(&mut open);
        open
    }

    fn write_computed(&self, open: &mut postgres_client::Client) {
        let l = &self.lineage;
        open.execute(
            "INSERT INTO computed_versions (cell_id, tx, tx_at, asof, asof_at, receipt_hash)
             VALUES ($1, $2, datumesh_instant($2), $3, datumesh_instant($3), $4)
             ON CONFLICT (cell_id, tx, asof) DO NOTHING",
            &[&self.cell, &day(2), &day(2), &self.rh],
        )
        .unwrap();
        let born: i64 = 1;
        open.execute(
            "INSERT INTO computed_checks (cell_id, tx, asof, receipt_hash, fns, names, name_fns, hosts,
                input_licences, born_seq, born_recorded, checked_seq, checked_recorded)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $10, $11)
             ON CONFLICT DO NOTHING",
            &[
                &self.cell,
                &day(2),
                &day(2),
                &self.rh,
                &l.fns,
                &l.names,
                &l.name_fns,
                &l.hosts,
                &l.input_licences,
                &born,
                &day(2),
            ],
        )
        .unwrap();
    }
}

use datumesh_store::pg_unstable::postgres as postgres_client;

fn nothing_open_seq_taken_is_the_horizon(b: Backend) {
    let w = World::new(b);
    let h = w.horizon();
    assert!(h > 0, "a version was written");
    assert_eq!(w.taken(), Some(h), "no writer open: the highest number taken is the horizon");
    // and after one more version
    put_member(&w.s, &kcell(&w.f, 2), "2", &day(3), &day(3));
    let h2 = w.horizon();
    assert!(h2 > h);
    assert_eq!(w.taken(), Some(h2));
}

fn an_empty_store_has_taken_nothing(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    assert_eq!(s.seq_taken().unwrap_or_else(|e| panic!("seq_taken: {e:?}")), Some(s.seq_horizon().unwrap().max(0)));
}

backends!(nothing_open_seq_taken_is_the_horizon, an_empty_store_has_taken_nothing,);

#[test]
fn pg_a_version_writer_open_horizon_is_unknown_and_seq_taken_reaches_its_number() {
    let w = World::new(Backend::Pg);
    let before = w.horizon();
    let (mut open, seq) = w.open_version_writer();
    assert!(seq > before);
    assert_eq!(w.horizon(), 0, "a writer is open: the horizon is unknown");
    let t = w.taken().expect("PostgreSQL can tell");
    assert!(t >= seq, "seq_taken {t} must be at least the open writer's number {seq}");
    assert!(t > before, "and above the horizon read before: a version may be coming");
    open.batch_execute("COMMIT").unwrap();
    assert_eq!(w.horizon(), seq);
    assert_eq!(w.taken(), Some(seq));
}

#[test]
fn pg_a_computed_result_writer_open_takes_no_number() {
    let w = World::new(Backend::Pg);
    let before = w.horizon();
    assert!(before > 0);
    // Stands for a request storing a computed result (put_computed_checked) mid-transaction.
    let mut open = w.open_computed_writer();
    assert_eq!(w.horizon(), 0, "a writer is open: the horizon is unknown");
    assert_eq!(w.taken(), Some(before), "but it took no order number: seq_taken is what the horizon read before");
    open.batch_execute("COMMIT").unwrap();
    assert_eq!(w.horizon(), before, "committed: still no new number");
    assert_eq!(w.taken(), Some(before));
}

#[test]
fn pg_a_check_row_writer_open_takes_no_number() {
    let w = World::new(Backend::Pg);
    // the computed version committed without its check (what put_computed leaves)
    w.s.put_computed(&w.cell, &day(2), &w.rh).unwrap();
    let before = w.horizon();
    let mut open = w.db.pg().client();
    open.batch_execute("BEGIN").unwrap();
    let l = &w.lineage;
    let born: i64 = before;
    // the statement of put_check_if_absent
    let n = open
        .execute(
            "INSERT INTO computed_checks (cell_id, tx, asof, receipt_hash, fns, names, name_fns, hosts,
                input_licences, born_seq, born_recorded, checked_seq, checked_recorded)
             SELECT cv.cell_id, cv.tx, cv.asof, cv.receipt_hash, $5::text[], $6::text[], $7::text[],
                $8::text[], $9::text[], $10::bigint, $11::text, $10::bigint, $11::text
               FROM computed_versions cv
              WHERE cv.cell_id = $1 AND cv.tx = $2 AND cv.asof = $3 AND cv.receipt_hash = $4
             ON CONFLICT DO NOTHING",
            &[
                &w.cell,
                &day(2),
                &day(2),
                &w.rh,
                &l.fns,
                &l.names,
                &l.name_fns,
                &l.hosts,
                &l.input_licences,
                &born,
                &day(2),
            ],
        )
        .unwrap();
    assert_eq!(n, 1, "the check row was written in the open transaction");
    assert_eq!(w.horizon(), 0, "a writer is open: the horizon is unknown");
    assert_eq!(w.taken(), Some(before));
    open.batch_execute("COMMIT").unwrap();
    assert_eq!(w.taken(), Some(before));
}

#[test]
fn pg_a_number_taken_by_a_transaction_that_rolled_back_still_counts() {
    let w = World::new(Backend::Pg);
    let before = w.horizon();
    let (mut open, seq) = w.open_version_writer();
    assert!(seq > before);
    open.batch_execute("ROLLBACK").unwrap();
    let t = w.taken().expect("PostgreSQL can tell");
    assert!(t >= seq, "seq_taken {t} counts the number {seq} the rolled-back writer took");
    // a sequence is not rolled back: nothing committed carries it
    assert_eq!(w.db.int("SELECT coalesce(max(seq), 0) FROM versions"), before);
}

#[test]
fn pg_seq_taken_while_a_version_writer_and_a_computed_writer_are_both_open() {
    let w = World::new(Backend::Pg);
    let (mut v, seq) = w.open_version_writer();
    let mut c = w.open_computed_writer();
    assert_eq!(w.horizon(), 0);
    assert!(w.taken().unwrap() >= seq);
    v.batch_execute("COMMIT").unwrap();
    c.batch_execute("COMMIT").unwrap();
    assert_eq!(w.taken(), Some(seq));
}
