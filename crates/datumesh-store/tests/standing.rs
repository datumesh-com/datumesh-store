//! `Store::standing(lineage, asof, current)` on both backends (track 1, 25 Dec; test writer's; branch all-in): what a check over a
//! lineage is judged by in one statement: its high-water and whether each of its names resolves as of `asof` to the function it
//! resolved to then. The names are judged by what they mean, not by when they were bound: with no recording clock a binding is
//! recorded at its own `tx`, so a binding of the past that is stored after a computation would look seen by its `name_tx` (the
//! proved fault; datumesh-local runs on SQLite without a recording clock). These tests use a store with no recording clock.
//!
//! 1. nothing changed: every name stands; 2. a name bound to another function, dated after the check: it does not stand; 3. the
//!    same dated BEFORE the check and stored later: it does not stand (and its `name_tx` alone would have looked seen); 4. bound again
//!    to the SAME function: it stands; 5. closed (a withdrawn name): it resolves to nothing as of the close, so it does not stand
//!    (the doc: "whether each of its names resolves as of `asof` to the function it resolved to then"), and stands as of an `asof`
//!    before the close; 6. `asof` in the past against a later binding: it stands as of that `asof`; 7. a lineage with no names, and
//!    with two names of which one moved; 8. the high-water returned with it equals `high_water`'s own.

#[macro_use]
mod common;

use common::*;
use datumesh_core::Type;
use datumesh_store::Lineage;

const NAME_F: &str = "slices.example.org/f";
const NAME_G: &str = "slices.example.org/g";

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

struct W {
    db: TestDb,
    s: TStore,
    hf: String,
    hf2: String,
    hg: String,
    hg2: String,
}

fn function(s: &TStore, body: &str) -> String {
    s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], body)).unwrap()
}

/// NAME_F bound to `hf` and NAME_G to `hg` at day 1, a member version of `hf` at day 1; `hf2` and `hg2` other functions, not
/// bound. A store with no recording clock (`slice_store`: the default).
impl W {
    fn new(b: Backend) -> W {
        let db = TestDb::migrated(b);
        let s = slice_store(&db);
        let (hf, hf2, hg, hg2) = (function(&s, "f"), function(&s, "f2"), function(&s, "g"), function(&s, "g2"));
        s.bind_name(NAME_F, &hf, &day(1)).unwrap();
        s.bind_name(NAME_G, &hg, &day(1)).unwrap();
        let c = slice_cell("f", &hf, &[("k", sc(Type::Number, "1"))]);
        put_member(&s, &c, "1", &day(1), &day(1));
        W { db, s, hf, hf2, hg, hg2 }
    }

    fn lineage(&self, names: &[(&str, &str)]) -> Lineage {
        Lineage {
            fns: vec![self.hf.clone()],
            names: names.iter().map(|(n, _)| n.to_string()).collect(),
            name_fns: names.iter().map(|(_, h)| h.to_string()).collect(),
            hosts: vec![SLICE_HOST.to_string()],
            input_licences: vec![],
        }
    }

    fn stands(&self, l: &Lineage, asof: &str, current: bool) -> bool {
        self.s.standing(l, asof, current).unwrap_or_else(|e| panic!("standing: {e:?}")).1
    }
}

/// 1. Nothing changed: every name stands.
fn nothing_changed_every_name_stands(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf), (NAME_G, &w.hg)]);
    assert!(w.stands(&l, &day(9), true));
    assert!(w.stands(&l, &day(9), false));
    assert!(w.stands(&l, &day(2), false));
}

/// 2. A name bound to another function, dated after the check: it does not stand.
fn a_name_bound_to_another_function_after_the_check_does_not_stand(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf)]);
    assert!(w.stands(&l, &day(5), true), "before the binding");
    w.s.bind_name(NAME_F, &w.hf2, &day(7)).unwrap();
    assert!(!w.stands(&l, &day(9), true), "the name now means another function");
    assert!(!w.stands(&l, &day(9), false));
}

/// 3. The same dated BEFORE the check (day 3, the check at day 5) and stored later, in a store without a recording clock: it
///    does not stand, though its `name_tx` (day 3) is not after the check's recording (day 5).
fn a_binding_dated_before_the_check_and_stored_later_does_not_stand(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf)]);
    assert!(w.stands(&l, &day(5), true));
    w.s.bind_name(NAME_F, &w.hf2, &day(3)).unwrap();
    let (hw, stands) = w.s.standing(&l, &day(9), true).unwrap();
    assert!(!stands, "the name means another function from day 3: the check at day 5 covered the old one");
    assert!(
        hw.name_tx.as_str() <= day(5).as_str(),
        "its name_tx alone ({}) would look seen by a check at day 5",
        hw.name_tx
    );
}

/// 4. Bound again to the SAME function: it stands.
fn a_name_bound_again_to_the_same_function_stands(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf)]);
    w.s.bind_name(NAME_F, &w.hf, &day(6)).unwrap();
    assert!(w.stands(&l, &day(9), true));
    assert!(w.stands(&l, &day(9), false));
}

/// 5. A closed name resolves to nothing as of the close: it does not stand then, and stands as of an asof before it.
fn a_closed_name_does_not_stand_after_the_close_and_stands_before_it(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf)]);
    w.s.close_binding(NAME_F, &day(6)).unwrap();
    assert!(!w.stands(&l, &day(9), true), "closed: it resolves to nothing");
    assert!(!w.stands(&l, &day(6), false), "as of the close");
    assert!(w.stands(&l, &day(5), false), "as of before the close: the binding it had");
}

/// 6. `asof` in the past against a later binding: it stands as of that `asof`.
fn an_asof_in_the_past_stands_against_a_later_binding(b: Backend) {
    let w = W::new(b);
    let l = w.lineage(&[(NAME_F, &w.hf)]);
    w.s.bind_name(NAME_F, &w.hf2, &day(7)).unwrap();
    assert!(w.stands(&l, &day(5), false), "as of day 5 the name still means hf");
    assert!(!w.stands(&l, &day(9), false), "as of day 9 it means hf2");
    assert!(!w.stands(&l, &day(7), false), "as of the binding's own tx");
}

/// 7. A lineage with no names stands whatever is bound; with two names of which one moved it does not.
fn a_lineage_with_no_names_and_one_with_two_of_which_one_moved(b: Backend) {
    let w = W::new(b);
    let none = w.lineage(&[]);
    w.s.bind_name(NAME_F, &w.hf2, &day(7)).unwrap();
    assert!(w.stands(&none, &day(9), true), "no names: nothing to move");
    let two = w.lineage(&[(NAME_F, &w.hf), (NAME_G, &w.hg)]);
    assert!(!w.stands(&two, &day(9), true), "F moved, G did not");
    let g_only = w.lineage(&[(NAME_G, &w.hg)]);
    assert!(w.stands(&g_only, &day(9), true), "G alone did not move");
    w.s.bind_name(NAME_G, &w.hg2, &day(8)).unwrap();
    assert!(!w.stands(&g_only, &day(9), true), "now G moved");
}

/// 8. The high-water returned with it equals `high_water`'s own (current, and as of an instant).
fn the_high_water_returned_equals_high_waters_own(b: Backend) {
    let w = W::new(b);
    w.s.bind_name(NAME_F, &w.hf2, &day(3)).unwrap();
    w.s.bind_name(NAME_G, &w.hg2, &day(8)).unwrap();
    let c = slice_cell("f", &w.hf, &[("k", sc(Type::Number, "2"))]);
    put_member(&w.s, &c, "2", &day(4), &day(4));
    for l in [w.lineage(&[]), w.lineage(&[(NAME_F, &w.hf)]), w.lineage(&[(NAME_F, &w.hf), (NAME_G, &w.hg)])] {
        for (asof, current) in [(day(9), true), (day(9), false), (day(5), false), (day(2), false)] {
            let (hw, _) = w.s.standing(&l, &asof, current).unwrap();
            let own = w.s.high_water(&l, (!current).then_some(asof.as_str())).unwrap();
            assert_eq!(hw, own, "{asof} current {current}, names {:?}", l.names);
        }
    }
    let _ = &w.db;
}

backends!(
    nothing_changed_every_name_stands,
    a_name_bound_to_another_function_after_the_check_does_not_stand,
    a_binding_dated_before_the_check_and_stored_later_does_not_stand,
    a_name_bound_again_to_the_same_function_stands,
    a_closed_name_does_not_stand_after_the_close_and_stands_before_it,
    an_asof_in_the_past_stands_against_a_later_binding,
    a_lineage_with_no_names_and_one_with_two_of_which_one_moved,
    the_high_water_returned_equals_high_waters_own,
);
