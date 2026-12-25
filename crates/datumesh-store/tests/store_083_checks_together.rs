//! Store, `record_checked_many` (track 1, 25 Dec; test writer's; written against `CheckMove { cell_id, tx, asof, read: (seq, recorded),
//! checked: (seq, recorded), lineage: Option<&Lineage> }` and `Store::record_checked_many(&[CheckMove]) -> Result<()>`, source 20dc995, not
//! compiled). Many checks moved in one transaction, each only where it was read. Both backends.
//!
//! 1. moved from where it was read: the check goes to the greater of its own and the proof's values;
//! 2. not moved when the number, the time or the mark differs from what was read;
//! 3. a later number already there is kept (a proof older than the row's own moves nothing back);
//! 4. an item with a lineage is widened, wherever the check stands now (as `widen_check` does);
//! 5. an empty list is Ok and writes nothing;
//! 6. a wrong cell id writes nothing at all (an item before it is not moved either);
//! 7. two callers with the same 200 rows in opposite orders both end well.

#[macro_use]
mod common;

use std::sync::Barrier;

use common::*;
use datumesh_core::Receipt;
use datumesh_store::{CheckMove, Lineage};

const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const G: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const NAME_F: &str = "slices.example.org/f";
const NAME_G: &str = "slices.example.org/g";
const OTHER_HOST: &str = "other.example.org";

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

fn lineage(fns: &[&str], names: &[(&str, &str)], hosts: &[&str], licences: &[&str]) -> Lineage {
    Lineage {
        fns: fns.iter().map(|s| s.to_string()).collect(),
        names: names.iter().map(|n| n.0.to_string()).collect(),
        name_fns: names.iter().map(|n| n.1.to_string()).collect(),
        hosts: hosts.iter().map(|s| s.to_string()).collect(),
        input_licences: licences.iter().map(|s| s.to_string()).collect(),
    }
}

/// The lineage a version is born with: function F under the name f, the slice host, an open licence.
fn born_lineage() -> Lineage {
    lineage(&[F], &[(NAME_F, F)], &[SLICE_HOST], &["CC-BY-4.0"])
}

struct W {
    db: TestDb,
    s: TStore,
    input: String,
    cell: String,
}

impl W {
    fn new(b: Backend) -> W {
        let db = TestDb::migrated(b);
        let s = db.store();
        put_vector_keys(&s, &vector("receipt/stored-number"));
        let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
        let cell = Receipt::from_json(&lineage_with(&[&input], "110", &day(2), &day(2))).unwrap().cell().id();
        W { db, s, input, cell }
    }

    /// A computed version at `tx` with its check, born at (5, day 3).
    fn checked(&self, tx: &str, value: &str) {
        let h = self.s.put_receipt(&lineage_with(&[&self.input], value, tx, tx)).unwrap();
        self.s.put_computed_checked(&self.cell, tx, &h, &born_lineage(), (5, &day(3))).unwrap();
    }

    fn check(&self, tx: &str) -> datumesh_store::CheckRow {
        self.s.held_check(&self.cell, tx).unwrap().expect("a version").1.expect("a check handed out")
    }

    fn stands(&self, tx: &str) -> (i64, String) {
        let c = self.check(tx);
        (c.checked_seq, c.checked_recorded)
    }

    fn many(&self, items: &[CheckMove<'_>]) -> datumesh_store::Result<()> {
        self.s.record_checked_many(items)
    }
}

fn mv<'a>(w: &'a W, tx: &'a str, read: (i64, &'a str), checked: (i64, &'a str)) -> CheckMove<'a> {
    CheckMove::new(&w.cell, tx, tx, read, checked)
}

/// 1. Moved from where it was read: to the greater of its own values and the proof's; the lineage and the born values stay.
fn a_check_is_moved_from_where_it_was_read(b: Backend) {
    let w = W::new(b);
    let (t2, t3, d3, d6) = (day(2), day(3), day(3), day(6));
    w.checked(&t2, "102");
    w.checked(&t3, "103");
    w.many(&[mv(&w, &t2, (5, &d3), (9, &d6)), mv(&w, &t3, (5, &d3), (9, &d6))]).unwrap();
    for tx in [&t2, &t3] {
        let c = w.check(tx);
        assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (9, d6.as_str()), "moved");
        assert_eq!(
            (c.born_seq, c.born_recorded.as_str(), c.lineage.clone()),
            (5, d3.as_str(), born_lineage()),
            "born values and lineage stay"
        );
    }
}

/// 2. Not moved when the number, the time or the mark differs from what was read.
fn a_check_that_is_not_where_it_was_read_is_not_moved(b: Backend) {
    let w = W::new(b);
    let (t2, t3, t4, d3, d4, d6) = (day(2), day(3), day(4), day(3), day(4), day(6));
    for (tx, v) in [(&t2, "102"), (&t3, "103"), (&t4, "104")] {
        w.checked(tx, v);
    }
    // The number differs (read 4, stands at 5), the time differs (read day 4, stands at day 3).
    w.many(&[mv(&w, &t2, (4, &d3), (9, &d6)), mv(&w, &t3, (5, &d4), (9, &d6))]).unwrap();
    assert_eq!(w.stands(&t2), (5, d3.clone()), "the number differs: not moved");
    assert_eq!(w.stands(&t3), (5, d3.clone()), "the time differs: not moved");
    // The mark differs: an old program's UPDATE moved the row and left the mark.
    w.db.exec(&format!(
        "UPDATE computed_checks SET checked_seq = 7, checked_recorded = '{}' WHERE tx = '{}'",
        day(5),
        t4
    ))
    .unwrap();
    assert!(w.s.held_check(&w.cell, &t4).unwrap().unwrap().1.is_none(), "setup: not handed out");
    w.many(&[mv(&w, &t4, (7, &day(5)), (9, &d6))]).unwrap();
    assert!(
        w.s.held_check(&w.cell, &t4).unwrap().unwrap().1.is_none(),
        "a row that is not good does not become trusted"
    );
}

/// 3. A later number already there is kept: a proof older than the check never moves it back.
fn a_later_number_already_there_is_kept(b: Backend) {
    let w = W::new(b);
    let (t2, d1, d3, d6) = (day(2), day(1), day(3), day(6));
    w.checked(&t2, "102");
    w.many(&[mv(&w, &t2, (5, &d3), (9, &d6))]).unwrap();
    // Another proof read it where it stood before and found it fresh at an older point.
    w.many(&[mv(&w, &t2, (9, &d6), (3, &d1))]).unwrap();
    assert_eq!(w.stands(&t2), (9, d6.clone()), "a later number is kept");
    w.many(&[mv(&w, &t2, (5, &d3), (7, &day(5)))]).unwrap();
    assert_eq!(w.stands(&t2), (9, d6), "and a proof that read it elsewhere moves nothing");
}

/// 4. An item with a lineage is widened, wherever the check stands now.
fn an_item_with_a_lineage_is_widened(b: Backend) {
    let w = W::new(b);
    let (t2, t3, d3, d5, d6) = (day(2), day(3), day(3), day(5), day(6));
    w.checked(&t2, "102");
    w.checked(&t3, "103");
    let wider = lineage(&[G], &[(NAME_G, G)], &[OTHER_HOST], &["CC0-1.0"]);
    // Where it was read: moved and widened. Elsewhere (another process moved it to 9, day 6): widened, the greater values stay.
    w.many(&[mv(&w, &t2, (5, &d3), (7, &d5)).widen(&wider)]).unwrap();
    let c = w.check(&t2);
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (7, d5.as_str()));
    assert_eq!(c.lineage.fns, vec![F.to_string(), G.to_string()]);
    assert_eq!(c.lineage.hosts, sorted(vec![SLICE_HOST.to_string(), OTHER_HOST.to_string()]));
    w.many(&[mv(&w, &t3, (5, &d3), (9, &d6))]).unwrap();
    w.many(&[mv(&w, &t3, (5, &d3), (8, &d5)).widen(&wider)]).unwrap();
    let c = w.check(&t3);
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (9, d6.as_str()), "the greater values stay");
    assert_eq!(c.lineage.fns, vec![F.to_string(), G.to_string()], "and what the proof rested on is added");
}

/// 5. An empty list is Ok and writes nothing.
fn an_empty_list_writes_nothing(b: Backend) {
    let w = W::new(b);
    let t2 = day(2);
    w.checked(&t2, "102");
    let before = w.stands(&t2);
    w.many(&[]).unwrap();
    assert_eq!(w.stands(&t2), before);
}

/// 6. A wrong cell id writes nothing at all: an item before it is not moved either.
fn a_wrong_cell_id_writes_nothing_at_all(b: Backend) {
    let w = W::new(b);
    let (t2, d3, d6) = (day(2), day(3), day(6));
    w.checked(&t2, "102");
    let bad = CheckMove::new("not-a-cell-id", &t2, &t2, (5, &d3), (9, &d6));
    assert!(w.many(&[mv(&w, &t2, (5, &d3), (9, &d6)), bad]).is_err(), "a cell id that is not a hash is refused");
    assert_eq!(w.stands(&t2), (5, d3), "nothing was moved, the item before the bad one included");
}

/// 7. Two callers with the same 200 rows in opposite orders both end well (no deadlock, every row moved).
fn two_callers_with_the_same_rows_in_opposite_orders_both_end_well(b: Backend) {
    const ROWS: usize = 200;
    let w = W::new(b);
    let tx = |i: usize| format!("2024-04-01T{:02}:{:02}:00.000000Z", i / 60, i % 60);
    for i in 0..ROWS {
        w.checked(&tx(i), &format!("{}", 1000 + i));
    }
    let txs: Vec<String> = (0..ROWS).map(tx).collect();
    let (d3, d6, d7) = (day(3), day(6), day(7));
    let forward: Vec<CheckMove<'_>> = txs.iter().map(|t| CheckMove::new(&w.cell, t, t, (5, &d3), (9, &d6))).collect();
    let backward: Vec<CheckMove<'_>> =
        txs.iter().rev().map(|t| CheckMove::new(&w.cell, t, t, (5, &d3), (11, &d7))).collect();
    let (sa, sb) = (w.db.bare_store(), w.db.bare_store());
    let barrier = Barrier::new(2);
    let (ra, rb) = std::thread::scope(|s| {
        let a = s.spawn(|| {
            barrier.wait();
            sa.record_checked_many(&forward)
        });
        let c = s.spawn(|| {
            barrier.wait();
            sb.record_checked_many(&backward)
        });
        (a.join().unwrap(), c.join().unwrap())
    });
    ra.unwrap_or_else(|e| panic!("A: {e:?}"));
    rb.unwrap_or_else(|e| panic!("B: {e:?}"));
    for t in &txs {
        let (seq, rec) = w.stands(t);
        assert!(seq == 9 || seq == 11, "{t}: moved by one of them: {seq}");
        assert!(rec == d6 || rec == d7, "{t}: {rec}");
        assert_eq!((seq == 11), (rec == d7), "{t}: the number and the time of one proof, never mixed");
    }
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

backends!(
    a_check_is_moved_from_where_it_was_read,
    a_check_that_is_not_where_it_was_read_is_not_moved,
    a_later_number_already_there_is_kept,
    an_item_with_a_lineage_is_widened,
    an_empty_list_writes_nothing,
    a_wrong_cell_id_writes_nothing_at_all,
    two_callers_with_the_same_rows_in_opposite_orders_both_end_well,
);
