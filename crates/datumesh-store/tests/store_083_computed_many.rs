//! Store, `put_computed_many` (track 1, 25 Dec; test writer's, written before the method exists, so this file does not
//! compile until the trait gains it: the expected red). The engine writes the computed versions of one request in
//! transactions of up to 256, each item with its lineage check, one outcome for each item. Names are PROVISIONAL.
//!
//! ```text
//! #[non_exhaustive] #[derive(Clone, Copy, Debug)]
//! pub struct ComputedWrite<'a> {
//!     pub cell_id: &'a str, pub tx: &'a str, pub receipt_hash: &'a str, pub lineage: &'a Lineage, pub born: (i64, &'a str),
//! }
//! impl<'a> ComputedWrite<'a> { pub fn new(cell_id, tx, receipt_hash, lineage, born) -> Self }
//! #[non_exhaustive] #[derive(Clone, Copy, Debug, PartialEq, Eq)]
//! pub enum ComputedOutcome { Written, Conflict }
//! /// Each item as `put_computed_checked` writes it (the version and its check). One outcome for each item, in order:
//! /// `Written`, or `Conflict` when another receipt is at the same cell, tx and asof (that version is kept, nothing is
//! /// written for the item). All or nothing otherwise: an item whose receipt is not stored makes the call fail and leaves
//! /// none of its versions, on both backends (a transaction on each). Uses no order number of `versions`.
//! fn put_computed_many(&self, items: &[ComputedWrite<'_>]) -> Result<Vec<ComputedOutcome>>;
//! ```
//!
//! f: a conflict in the middle of a call; g: an item whose receipt is not stored; h: born order number, lineage and as-of
//! of each check are as `put_computed_checked` writes them, and no order number of `versions` is used up.
//! Every test runs on both backends.

#[macro_use]
mod common;

use common::*;
use datumesh_core::Receipt;
use datumesh_store::{ComputedOutcome, ComputedWrite, Lineage};

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const G: &str = "2222222222222222222222222222222222222222222222222222222222222222";

fn lineage(fns: &[&str], licences: &[&str]) -> Lineage {
    Lineage {
        fns: fns.iter().map(|s| s.to_string()).collect(),
        names: vec!["slices.example.org/f".to_string()],
        name_fns: vec![fns.first().copied().unwrap_or("").to_string()],
        hosts: vec![SLICE_HOST.to_string()],
        input_licences: licences.iter().map(|s| s.to_string()).collect(),
    }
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

    /// The receipt of the computed cell at `d` (tx = asof) with `value`; its bytes and hash. Not stored.
    fn receipt(&self, value: &str, d: u32) -> (Vec<u8>, String) {
        let bytes = lineage_with(&[&self.input], value, &day(d), &day(d));
        let hash = Receipt::from_json(&bytes).unwrap().hash().to_string();
        (bytes, hash)
    }

    fn put(&self, value: &str, d: u32) -> String {
        self.s.put_receipt(&self.receipt(value, d).0).unwrap()
    }
}

/// f. Three items, the middle one conflicting (another receipt is already the computed version at its cell, tx and
///    asof): the others are written with their checks, the middle one says Conflict and its version is the earlier one.
fn a_conflict_in_the_middle_leaves_the_others_written(b: Backend) {
    let w = W::new(b);
    let (r2, r3, r4) = (w.put("102", 2), w.put("103", 3), w.put("104", 4));
    let other = w.put("999", 3);
    w.s.put_computed(&w.cell, &day(3), &other).unwrap();
    let (l2, l3, l4) = (lineage(&[F], &["CC-BY-4.0"]), lineage(&[G], &[]), lineage(&[F, G], &["CC0-1.0"]));
    let (d2, d3, d4) = (day(2), day(3), day(4));
    let items = [
        ComputedWrite::new(&w.cell, &d2, &r2, &l2, (5, &d2)),
        ComputedWrite::new(&w.cell, &d3, &r3, &l3, (6, &d3)),
        ComputedWrite::new(&w.cell, &d4, &r4, &l4, (7, &d4)),
    ];
    let out = w.s.put_computed_many(&items).unwrap_or_else(|e| panic!("put_computed_many: {e:?}"));
    assert_eq!(out, vec![ComputedOutcome::Written, ComputedOutcome::Conflict, ComputedOutcome::Written]);
    assert_eq!(w.db.count("computed_versions"), 3, "the two written and the one that was there");
    assert_eq!(w.db.count("computed_checks"), 2, "a check for each written item, none for the conflict");
    let at = |d: u32| w.s.held_check(&w.cell, &day(d)).unwrap().expect("a version");
    assert_eq!(at(2).0.receipt_hash, r2);
    assert_eq!(at(3).0.receipt_hash, other, "the earlier receipt keeps the key");
    assert_eq!(at(3).1, None, "and has no check");
    assert_eq!(at(4).0.receipt_hash, r4);
    assert_eq!(at(4).1.unwrap().lineage, l4);
}

/// g. An item whose receipt is not stored: the call fails and none of its versions (or checks) is left, the items
///    before it included.
fn an_item_whose_receipt_is_not_stored_fails_the_whole_call(b: Backend) {
    let w = W::new(b);
    let r2 = w.put("102", 2);
    let missing = w.receipt("103", 3).1; // never stored
    let l = lineage(&[F], &["CC-BY-4.0"]);
    let (d2, d3) = (day(2), day(3));
    let items =
        [ComputedWrite::new(&w.cell, &d2, &r2, &l, (5, &d2)), ComputedWrite::new(&w.cell, &d3, &missing, &l, (6, &d3))];
    let r = w.s.put_computed_many(&items);
    assert!(r.is_err(), "a receipt that is not stored: the call fails, not {r:?}");
    assert_eq!(w.db.count("computed_versions"), 0, "none of its versions");
    assert_eq!(w.db.count("computed_checks"), 0, "none of its checks");
    // The same call without the bad item works (the failure was the item, not the setup).
    let ok = w.s.put_computed_many(&items[..1]).unwrap();
    assert_eq!(ok, vec![ComputedOutcome::Written]);
    assert_eq!(w.db.count("computed_versions"), 1);
}

/// h. Born order number, lineage and as-of of each check are those given, as `put_computed_checked` writes them (a
///    reference store written item by item), and no order number of `versions` is used up.
fn the_checks_are_as_put_computed_checked_writes_them_and_no_order_number_is_used(b: Backend) {
    let w = W::new(b);
    let reference = W::new(b);
    let mut items_spec = Vec::new();
    for (i, d) in (2..8u32).enumerate() {
        let hash = w.put(&format!("{}", 100 + d), d);
        assert_eq!(reference.put(&format!("{}", 100 + d), d), hash, "the same receipt in both stores");
        let l = lineage(&[F, G][..1 + i % 2], &[["CC-BY-4.0", "CC0-1.0"][i % 2]]);
        items_spec.push((d, day(d), hash, l, (10 + i as i64, day(d + 10))));
    }
    let horizon = (w.s.seq_horizon().unwrap(), w.s.seq_taken().unwrap());
    let items: Vec<ComputedWrite<'_>> =
        items_spec.iter().map(|(_, tx, h, l, born)| ComputedWrite::new(&w.cell, tx, h, l, (born.0, &born.1))).collect();
    let out = w.s.put_computed_many(&items).unwrap();
    assert_eq!(out, vec![ComputedOutcome::Written; items.len()]);
    for (d, _, h, l, born) in &items_spec {
        reference.s.put_computed_checked(&reference.cell, &day(*d), h, l, (born.0, &born.1)).unwrap();
    }
    for (d, _, _, l, born) in &items_spec {
        let got = w.s.held_check(&w.cell, &day(*d)).unwrap().unwrap();
        let want = reference.s.held_check(&reference.cell, &day(*d)).unwrap().unwrap();
        assert_eq!(got.0, want.0, "the version at day {d}");
        let (gc, wc) = (got.1.expect("a check"), want.1.expect("a check"));
        assert_eq!(gc, wc, "the check at day {d}");
        assert_eq!(gc.lineage, *l, "lineage as given");
        assert_eq!((gc.born_seq, gc.born_recorded.as_str()), (born.0, born.1.as_str()), "born as given");
        assert_eq!((gc.checked_seq, gc.checked_recorded.as_str()), (born.0, born.1.as_str()), "checked starts as born");
    }
    assert_eq!((w.s.seq_horizon().unwrap(), w.s.seq_taken().unwrap()), horizon, "no order number of versions was used");
    if w.db.is_pg() {
        let last = |db: &TestDb| db.texts("SELECT last_value::text FROM versions_seq");
        assert_eq!(last(&w.db), last(&reference.db), "the sequence of versions did not move");
    }
}

backends!(
    a_conflict_in_the_middle_leaves_the_others_written,
    an_item_whose_receipt_is_not_stored_fails_the_whole_call,
    the_checks_are_as_put_computed_checked_writes_them_and_no_order_number_is_used,
);
