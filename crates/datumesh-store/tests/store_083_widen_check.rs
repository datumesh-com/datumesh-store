//! Store, `widen_check` (track 1, 25 Dec; test writer's; written against the signature the implementer gave:
//! `Store::widen_check(cell_id, tx, asof, &Lineage, (checked_seq, checked_recorded)) -> Result<()>`, source d092579, not compiled). A
//! figure kept because its value came out equal may rest on other functions than those it was first computed from: a moved check names what
//! the new proof rested on. Both backends.
//!
//! 1. functions, hosts and licences not yet named are added, the old ones stay, sorted and once each; born values unchanged; the checked
//!    values become the greater; `held_check` still hands the row out;
//! 2. a name in both with another function: that of the call with the later number wins, with an older number the row keeps its own;
//!    names and name_fns stay in step;
//! 3. no row, or a row whose mark is not good (moved by an old program's UPDATE): nothing is written, and the row does not become trusted;
//! 4. a row marked "2 <seq> <recorded>" (the previous release's) is not handed out, and `put_computed_many` replaces it;
//! 5. two connections widening one row at once with different functions: both are there afterwards;
//! 6. `record_checked` after `widen_check` keeps what was added.

#[macro_use]
mod common;

use std::sync::Barrier;

use common::*;
use datumesh_core::Receipt;
use datumesh_store::{ComputedWrite, Lineage};

const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const G: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const H: &str = "3333333333333333333333333333333333333333333333333333333333333333";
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

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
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

    /// A computed version at day `d` with its check (the lineage and born values given): the receipt stored first. Returns its hash.
    fn checked(&self, d: u32, l: &Lineage, born_seq: i64) -> String {
        let h = self.s.put_receipt(&lineage_with(&[&self.input], &format!("{}", 100 + d), &day(d), &day(d))).unwrap();
        self.s.put_computed_checked(&self.cell, &day(d), &h, l, (born_seq, &day(3))).unwrap();
        h
    }

    fn held(&self, d: u32) -> (datumesh_store::Version, Option<datumesh_store::CheckRow>) {
        self.s.held_check(&self.cell, &day(d)).unwrap().expect("a version")
    }

    fn widen(&self, d: u32, l: &Lineage, seq: i64, recorded: &str) {
        self.s.widen_check(&self.cell, &day(d), &day(d), l, (seq, recorded)).unwrap();
    }

    /// The columns of the row as the database holds them, as one text (what a read through the store would not show of a row it
    /// does not hand out).
    fn raw(&self, d: u32) -> Vec<Vec<String>> {
        self.db.texts(&format!(
            "SELECT {} || '|' || checked_seq || '|' || checked_recorded || '|' || mark FROM computed_checks WHERE tx = '{}'",
            self.db.pick("fns::text || names::text || name_fns::text || hosts::text || input_licences::text", "CAST(fns AS TEXT) || CAST(names AS TEXT) || CAST(name_fns AS TEXT) || CAST(hosts AS TEXT) || CAST(input_licences AS TEXT)"),
            day(d)
        ))
    }
}

/// 1. Added, once each, sorted; born unchanged; the greater checked values; still handed out.
fn what_the_new_proof_rested_on_is_added_once_each_and_sorted(b: Backend) {
    let w = W::new(b);
    w.checked(2, &born_lineage(), 5);
    let wider = lineage(&[G, F], &[(NAME_G, G)], &[OTHER_HOST, SLICE_HOST], &["CC0-1.0", "CC-BY-4.0"]);
    w.widen(2, &wider, 9, &day(6));
    let c = w.held(2).1.expect("still handed out");
    assert_eq!(c.lineage.fns, vec![F.to_string(), G.to_string()]);
    assert_eq!(c.lineage.names, vec![NAME_F.to_string(), NAME_G.to_string()]);
    assert_eq!(c.lineage.name_fns, vec![F.to_string(), G.to_string()], "names and name_fns in step");
    assert_eq!(c.lineage.hosts, sorted(vec![SLICE_HOST.to_string(), OTHER_HOST.to_string()]));
    assert_eq!(c.lineage.input_licences, sorted(vec!["CC-BY-4.0".to_string(), "CC0-1.0".to_string()]));
    assert_eq!((c.born_seq, c.born_recorded.as_str()), (5, day(3).as_str()), "born values unchanged");
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (9, day(6).as_str()), "the greater checked values");
    // Again, and with a smaller number: once each, and the checked values stay the greater.
    w.widen(2, &wider, 2, &day(1));
    let again = w.held(2).1.expect("still handed out");
    assert_eq!(again.lineage, c.lineage, "widening with what is there changes nothing: once each");
    assert_eq!((again.checked_seq, again.checked_recorded.as_str()), (9, day(6).as_str()));
    assert_eq!(w.db.count("computed_checks"), 1, "no row is added");
}

/// 2. A name in both with another function: the call with the later number wins; an older number keeps the row's own.
fn a_name_in_both_goes_to_the_later_proof(b: Backend) {
    let moved = lineage(&[G], &[(NAME_F, G)], &[SLICE_HOST], &["CC-BY-4.0"]);
    let w = W::new(b);
    w.checked(2, &born_lineage(), 5);
    w.widen(2, &moved, 9, &day(6));
    let c = w.held(2).1.expect("handed out");
    assert_eq!(
        (c.lineage.names.clone(), c.lineage.name_fns.clone()),
        (vec![NAME_F.to_string()], vec![G.to_string()]),
        "the later number wins"
    );
    assert_eq!(c.lineage.fns, vec![F.to_string(), G.to_string()], "both functions are named");
    let w = W::new(b);
    w.checked(2, &born_lineage(), 5);
    w.widen(2, &moved, 2, &day(1));
    let c = w.held(2).1.expect("handed out");
    assert_eq!(
        (c.lineage.names.clone(), c.lineage.name_fns.clone()),
        (vec![NAME_F.to_string()], vec![F.to_string()]),
        "an older number: the row keeps its own"
    );
    assert_eq!(c.lineage.fns, vec![F.to_string(), G.to_string()], "the function is still added");
}

/// 3. No row, or a row whose mark is not good: nothing is written, and the row does not become trusted.
fn no_row_or_a_spoiled_mark_is_left_alone(b: Backend) {
    let w = W::new(b);
    let h = w.s.put_receipt(&lineage_with(&[&w.input], "102", &day(2), &day(2))).unwrap();
    w.s.put_computed(&w.cell, &day(2), &h).unwrap();
    // A version with no check: no row is made.
    w.widen(2, &lineage(&[G], &[(NAME_G, G)], &[SLICE_HOST], &[]), 9, &day(6));
    assert_eq!(w.db.count("computed_checks"), 0, "no row is made for a version with no check");
    // A cell with no version at all: Ok, nothing written.
    w.s.widen_check(&"0".repeat(64), &day(2), &day(2), &born_lineage(), (9, &day(6))).unwrap();
    assert_eq!(w.db.count("computed_checks"), 0);
    // A row an old program's UPDATE moved: its mark is no longer good.
    let w = W::new(b);
    w.checked(3, &born_lineage(), 5);
    w.db.exec(&format!(
        "UPDATE computed_checks SET checked_seq = 40, checked_recorded = '{}' WHERE tx = '{}'",
        day(8),
        day(3)
    ))
    .unwrap();
    assert!(w.held(3).1.is_none(), "setup: not handed out");
    let before = w.raw(3);
    w.widen(3, &lineage(&[G], &[(NAME_G, G)], &[OTHER_HOST], &["CC0-1.0"]), 90, &day(9));
    assert_eq!(w.raw(3), before, "nothing written");
    assert!(w.held(3).1.is_none(), "and the row did not become trusted");
}

/// 4. A row marked "2 <seq> <recorded>" is not handed out, and `put_computed_many` replaces it.
fn a_row_of_the_previous_marks_is_not_handed_out_and_put_computed_many_replaces_it(b: Backend) {
    let w = W::new(b);
    let h = w.checked(2, &born_lineage(), 5);
    w.db.exec("UPDATE computed_checks SET mark = '2 ' || checked_seq || ' ' || checked_recorded").unwrap();
    assert!(w.held(2).1.is_none(), "a row marked 2 is not handed out");
    w.widen(2, &lineage(&[G], &[(NAME_G, G)], &[SLICE_HOST], &[]), 9, &day(6));
    assert!(w.held(2).1.is_none(), "and widening it does not make it trusted");
    let l = lineage(&[H], &[(NAME_F, H)], &[SLICE_HOST], &["CC0-1.0"]);
    let d2 = day(2);
    let out = w.s.put_computed_many(&[ComputedWrite::new(&w.cell, &d2, &h, &l, (11, &d2))]).unwrap();
    eprintln!("store_widen: put_computed_many over a row marked 2: {out:?}");
    let c = w.held(2).1.expect("replaced, and handed out");
    assert_eq!((c.lineage, c.born_seq), (l, 11));
    assert_eq!(w.db.count("computed_checks"), 1, "one row for the version");
}

/// 5. Two connections widening one row at once with different functions: both are there afterwards.
fn two_connections_widening_one_row_both_are_kept(b: Backend) {
    let w = W::new(b);
    let (sa, sb) = (w.db.bare_store(), w.db.bare_store());
    for d in 2..=9u32 {
        w.checked(d, &born_lineage(), 5);
        let (la, lb) = (
            lineage(&[G], &[(NAME_G, G)], &[OTHER_HOST], &["CC0-1.0"]),
            lineage(&[H], &[("slices.example.org/h", H)], &[SLICE_HOST], &["ODbL-1.0"]),
        );
        let barrier = Barrier::new(2);
        let (ra, rb) = std::thread::scope(|s| {
            let a = s.spawn(|| {
                barrier.wait();
                sa.widen_check(&w.cell, &day(d), &day(d), &la, (8, &day(5)))
            });
            let c = s.spawn(|| {
                barrier.wait();
                sb.widen_check(&w.cell, &day(d), &day(d), &lb, (9, &day(6)))
            });
            (a.join().unwrap(), c.join().unwrap())
        });
        ra.unwrap_or_else(|e| panic!("day {d}, A: {e:?}"));
        rb.unwrap_or_else(|e| panic!("day {d}, B: {e:?}"));
        let c = w.held(d).1.expect("handed out");
        assert_eq!(
            c.lineage.fns,
            vec![F.to_string(), G.to_string(), H.to_string()],
            "day {d}: both functions are there"
        );
        assert_eq!(
            c.lineage.names,
            vec![NAME_F.to_string(), NAME_G.to_string(), "slices.example.org/h".to_string()],
            "day {d}"
        );
        assert_eq!(c.lineage.name_fns, vec![F.to_string(), G.to_string(), H.to_string()], "day {d}: in step");
        assert_eq!(c.lineage.hosts, sorted(vec![SLICE_HOST.to_string(), OTHER_HOST.to_string()]), "day {d}");
        assert_eq!(
            c.lineage.input_licences,
            sorted(vec!["CC-BY-4.0".to_string(), "CC0-1.0".to_string(), "ODbL-1.0".to_string()]),
            "day {d}"
        );
        assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (9, day(6).as_str()), "day {d}: the greater");
    }
}

/// 6. `record_checked` after `widen_check` keeps what was added.
fn record_checked_after_a_widening_keeps_what_was_added(b: Backend) {
    let w = W::new(b);
    w.checked(2, &born_lineage(), 5);
    w.widen(2, &lineage(&[G], &[(NAME_G, G)], &[OTHER_HOST], &["CC0-1.0"]), 7, &day(5));
    let widened = w.held(2).1.expect("handed out").lineage;
    w.s.record_checked(&w.cell, &day(2), &day(2), 20, &day(7)).unwrap();
    let c = w.held(2).1.expect("still handed out");
    assert_eq!(c.lineage, widened, "what was added stays");
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (20, day(7).as_str()));
}

backends!(
    what_the_new_proof_rested_on_is_added_once_each_and_sorted,
    a_name_in_both_goes_to_the_later_proof,
    no_row_or_a_spoiled_mark_is_left_alone,
    a_row_of_the_previous_marks_is_not_handed_out_and_put_computed_many_replaces_it,
    two_connections_widening_one_row_both_are_kept,
    record_checked_after_a_widening_keeps_what_was_added,
);
