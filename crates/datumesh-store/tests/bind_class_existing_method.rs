//! `bind_class` and a method that is already bound to its function from the same `tx` (the class layer; written 25 Dec before the
//! source change, both backends). Binding a class binds each method `N/m` to its function in the same transaction. A method
//! that is already bound to THAT function from the very `tx` of the class is accepted and left as it is (before: `NotLater`).
//!
//! 1. a method bound at `T` to `h`, then `bind_class` at `T` with that method = `h`: accepted; the class is bound from `T`; the
//!    method's binding is still one row, and resolves the same before and after;
//! 2. at `T` with another function bound for the method: `Error::NotLater`, as before (and nothing of the class is bound);
//! 3. the method bound later than `T`: `NotLater`;
//! 4. a second `bind_class` of the same class at `T`: refused, as before;
//! 5. a class with two methods, one already there and one not: both are bound afterwards.

#[macro_use]
mod common;

use common::*;
use datumesh_store::{Error, Store};

const CLASS: &str = "rates.example.org/fx_pair";
const RATE: &str = "rates.example.org/fx_pair/rate";
const SPOT: &str = "rates.example.org/fx_pair/spot";
const T1: &str = "2024-03-15T16:00:00.000000Z";
const T2: &str = "2024-03-18T10:00:00.000000Z";
const BEFORE: &str = "2024-03-15T15:59:59.999999Z";
const END: &str = "9999-12-31T23:59:59.999999Z";

fn rows_of(db: &TestDb, name: &str) -> i64 {
    db.int(&format!("SELECT count(*) FROM name_bindings WHERE fn_name = '{name}'"))
}

fn is_not_later(e: Error) -> bool {
    matches!(e, Error::NotLater { .. })
}

fn bound(b: Backend) -> (TestDb, TStore, TestClass, String, String) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let c = test_class();
    let h = put_test_class(&s, &c);
    let rate = fn_hash_of(&c.functions[0]);
    (db, s, c, h, rate)
}

fn an_existing_method_bound_from_the_same_tx_is_accepted(b: Backend) {
    let (db, s, c, h, rate) = bound(b);
    s.bind_name(RATE, &rate, T1).unwrap();
    let before = s.resolve_binding(RATE, END).unwrap().expect("bound by itself");
    assert_eq!((before.fn_hash.as_str(), before.tx.as_str()), (rate.as_str(), T1));
    assert_eq!(rows_of(&db, RATE), 1);
    s.bind_class(CLASS, &h, T1).unwrap_or_else(|e| panic!("accepted: {e:?}"));
    // the class is bound from T1
    assert_eq!(s.resolve_class(CLASS, BEFORE).unwrap(), None);
    assert_eq!(s.resolve_class(CLASS, T1).unwrap().as_deref(), Some(h.as_str()));
    let cb = s.resolve_class_binding(CLASS, END).unwrap().unwrap();
    assert_eq!((cb.class_hash.as_str(), cb.tx.as_str()), (h.as_str(), T1));
    // the method's binding is left as it was: one row, the same answer
    assert_eq!(rows_of(&db, RATE), 1, "still one row");
    let after = s.resolve_binding(RATE, END).unwrap().unwrap();
    assert_eq!((after.fn_hash.as_str(), after.tx.as_str()), (before.fn_hash.as_str(), before.tx.as_str()));
    assert_eq!(s.resolve_binding(RATE, T1).unwrap().unwrap().tx, T1);
    assert_eq!(s.resolve_name(RATE, BEFORE).unwrap(), None);
    let _ = c;
}

fn another_function_for_the_method_at_the_same_tx_is_refused(b: Backend) {
    let (db, s, _c, h, _rate) = bound(b);
    let other = s.put_descriptor(&fx_rate_descriptor()).unwrap();
    s.bind_name(RATE, &other, T1).unwrap();
    assert!(is_not_later(s.bind_class(CLASS, &h, T1).unwrap_err()), "NotLater, as before");
    assert_eq!(s.resolve_class(CLASS, END).unwrap(), None, "nothing of the class is bound");
    assert_eq!(s.resolve_name(SPOT, END).unwrap(), None, "nor its other method");
    assert_eq!(rows_of(&db, RATE), 1);
}

fn a_method_bound_later_than_the_class_tx_is_refused(b: Backend) {
    let (_db, s, _c, h, rate) = bound(b);
    s.bind_name(RATE, &rate, T2).unwrap();
    assert!(is_not_later(s.bind_class(CLASS, &h, T1).unwrap_err()), "NotLater");
    assert_eq!(s.resolve_class(CLASS, END).unwrap(), None);
}

fn a_second_bind_class_at_the_same_tx_is_refused_as_before(b: Backend) {
    let (db, s, _c, h, _rate) = bound(b);
    s.bind_class(CLASS, &h, T1).unwrap();
    assert!(is_not_later(s.bind_class(CLASS, &h, T1).unwrap_err()), "the class name itself at the same tx: NotLater");
    // and with the method already there from T1, the class name is still the one at fault
    let rows = rows_of(&db, RATE);
    assert!(is_not_later(s.bind_class(CLASS, &h, T1).unwrap_err()));
    assert_eq!(rows_of(&db, RATE), rows, "nothing was added");
}

fn two_methods_one_there_and_one_not_are_both_bound(b: Backend) {
    let (db, s, c, h, rate) = bound(b);
    let spot = fn_hash_of(&c.functions[1]);
    s.bind_name(RATE, &rate, T1).unwrap();
    s.bind_class(CLASS, &h, T1).unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(s.resolve_name(RATE, T1).unwrap().as_deref(), Some(rate.as_str()));
    assert_eq!(s.resolve_name(SPOT, T1).unwrap().as_deref(), Some(spot.as_str()));
    assert_eq!(s.resolve_binding(SPOT, T1).unwrap().unwrap().tx, T1);
    assert_eq!((rows_of(&db, RATE), rows_of(&db, SPOT)), (1, 1));
}

backends!(
    an_existing_method_bound_from_the_same_tx_is_accepted,
    another_function_for_the_method_at_the_same_tx_is_refused,
    a_method_bound_later_than_the_class_tx_is_refused,
    a_second_bind_class_at_the_same_tx_is_refused_as_before,
    two_methods_one_there_and_one_not_are_both_bound,
);
