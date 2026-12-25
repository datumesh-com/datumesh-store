//! The class layer: `Store::class_bindings_from(at)` (PROVISIONAL name and shape), one read of the class bindings for a
//! mesh that builds its views of classes from the store:
//!
//! ```text
//! // on Store (default body: Err(Error::Unsupported(..)); a store of 0.8.2 does not have it):
//! fn class_bindings_from(&self, at: &str) -> Result<Vec<(String, String, Option<String>)>>;   // (class name, tx, class hash)
//! ```
//!
//! For each class name, the binding that answers as of `at` (the latest with `tx <= at`, as `resolve_class_binding` takes
//! it) and every later one, ordered by (name, tx). A close is a binding with `None`. READING PINNED HERE: a close that
//! answers at `at` (the name's latest row with `tx <= at`) is listed, as `(name, tx, None)`: the caller learns that the
//! name is closed. Only class bindings are listed: not the function names a class binds (`<class>/<method>`), not a function
//! binding of the same name, not a class that is held (`put_class`) and never bound. Both backends; the default
//! `Unsupported` of other stores is not tested (the trait is sealed). Failing until the method exists: it does not compile.
//!
//! Also: the change marker's `catalogue` counter (0.7.3) moves when another handle binds or closes a class.

#[macro_use]
mod common;

use common::*;
use datumesh_store::{ChangeMarker, Store};

const T0: &str = "2024-03-14T00:00:00.000000Z";
const T1: &str = "2024-03-15T16:00:00.000000Z";
const T1B: &str = "2024-03-15T16:00:00.000001Z";
const T2: &str = "2024-03-18T10:00:00.000000Z";
const T3: &str = "2024-03-20T08:30:00.000000Z";
const T4: &str = "2024-03-22T08:30:00.000000Z";
const FUTURE: &str = "2030-01-01T00:00:00.000000Z";
const C: &str = "rates.example.org/fx_pair";
const D: &str = "rates.example.org/fx_pair_b";

type Row = (String, String, Option<String>);

fn rows(s: &TStore, at: &str) -> Vec<Row> {
    s.class_bindings_from(at).unwrap_or_else(|e| panic!("class_bindings_from({at}): {e:?}"))
}

fn row(name: &str, tx: &str, hash: Option<&str>) -> Row {
    (name.to_string(), tx.to_string(), hash.map(str::to_string))
}

fn world(b: Backend) -> (TestDb, TStore, String) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let h = put_test_class(&s, &test_class());
    (db, s, h)
}

fn marker(s: &TStore) -> ChangeMarker {
    s.change_marker().unwrap_or_else(|e| panic!("change_marker: {e:?}"))
}

fn no_classes_no_rows(b: Backend) {
    let (_db, s, _) = world(b);
    assert!(rows(&s, T1).is_empty());
    assert!(rows(&s, FUTURE).is_empty());
}

fn one_binding(b: Backend) {
    let (_db, s, h) = world(b);
    s.bind_class(C, &h, T1).unwrap();
    for at in [T1, T1B, T3, FUTURE] {
        assert_eq!(rows(&s, at), [row(C, T1, Some(&h))], "{at}");
    }
    // before the binding began it is a later one: listed
    assert_eq!(rows(&s, T0), [row(C, T1, Some(&h))]);
}

/// Bound twice: the one that answers as of `at` and the later ones, not the earlier ones.
fn bound_twice(b: Backend) {
    let (_db, s, h) = world(b);
    s.bind_class(C, &h, T1).unwrap();
    s.bind_class(C, &h, T3).unwrap();
    assert_eq!(rows(&s, T0), [row(C, T1, Some(&h)), row(C, T3, Some(&h))]);
    assert_eq!(rows(&s, T2), [row(C, T1, Some(&h)), row(C, T3, Some(&h))], "T1 answers at T2, T3 is later");
    assert_eq!(rows(&s, T3), [row(C, T3, Some(&h))], "T3 answers at T3; T1 is earlier");
    assert_eq!(rows(&s, T4), [row(C, T3, Some(&h))]);
}

/// A close before, at and after `at`; the close is a row with `None`.
fn a_close(b: Backend) {
    let (_db, s, h) = world(b);
    s.bind_class(C, &h, T1).unwrap();
    s.close_binding(C, T2).unwrap();
    assert_eq!(rows(&s, T1B), [row(C, T1, Some(&h)), row(C, T2, None)], "the close is after `at`");
    assert_eq!(rows(&s, T2), [row(C, T2, None)], "the close answers at its own instant");
    assert_eq!(rows(&s, T3), [row(C, T2, None)], "the close is before `at`: the name is closed");
    // bound again after the close
    s.bind_class(C, &h, T4).unwrap();
    assert_eq!(rows(&s, T3), [row(C, T2, None), row(C, T4, Some(&h))]);
    assert_eq!(rows(&s, T4), [row(C, T4, Some(&h))]);
}

/// A bind that starts in the future is listed, whatever `at` is before it.
fn a_bind_in_the_future(b: Backend) {
    let (_db, s, h) = world(b);
    s.bind_class(C, &h, FUTURE).unwrap();
    assert_eq!(rows(&s, T1), [row(C, FUTURE, Some(&h))]);
    assert_eq!(rows(&s, FUTURE), [row(C, FUTURE, Some(&h))]);
}

/// Ordered by name, then tx, whatever the order of binding.
fn ordered_by_name_then_tx(b: Backend) {
    let (_db, s, h) = world(b);
    let names = ["rates.example.org/c", "rates.example.org/a", "rates.example.org/b"];
    s.bind_class(names[0], &h, T1).unwrap();
    s.bind_class(names[1], &h, T2).unwrap();
    s.bind_class(names[2], &h, T3).unwrap();
    s.bind_class(names[1], &h, T4).unwrap();
    assert_eq!(
        rows(&s, T0),
        [
            row("rates.example.org/a", T2, Some(&h)),
            row("rates.example.org/a", T4, Some(&h)),
            row("rates.example.org/b", T3, Some(&h)),
            row("rates.example.org/c", T1, Some(&h)),
        ]
    );
}

/// A function binding of the same name is not a class binding; the methods a class binds are function names; a class that
/// is held and not bound is not listed.
fn only_class_bindings_are_listed(b: Backend) {
    let (_db, s, h) = world(b);
    let f = s.put_descriptor(&fx_rate_descriptor()).unwrap();
    s.bind_name(D, &f, T1).unwrap();
    assert!(rows(&s, T0).is_empty(), "a function name is not a class name");
    s.bind_class(C, &h, T1).unwrap();
    // `C/rate` and `C/spot` are bound as functions by bind_class: not listed
    assert_eq!(rows(&s, T0), [row(C, T1, Some(&h))]);
    // a held class that no name is bound to: not listed (put again under a second class is not needed)
    let _ = s.put_class(&test_class().bytes).unwrap();
    assert_eq!(rows(&s, T0).len(), 1);
}

/// Thousands of names in one statement: all of them, in order.
fn thousands_of_names(b: Backend) {
    let (_db, s, h) = world(b);
    let n = 2500;
    for i in 0..n {
        s.bind_class(&format!("rates.example.org/c{i:05}"), &h, T1).unwrap();
    }
    let got = rows(&s, T1);
    assert_eq!(got.len(), n);
    for (i, r) in got.iter().enumerate() {
        assert_eq!(r, &row(&format!("rates.example.org/c{i:05}"), T1, Some(&h)), "{i}");
    }
}

/// A bind and a close made through a second handle (its own pool) are seen by the first.
fn another_handle_is_seen(b: Backend) {
    let (db, s, h) = world(b);
    assert!(rows(&s, T1).is_empty());
    let other = db.open_again();
    other.bind_class(C, &h, T1).unwrap();
    assert_eq!(rows(&s, T1), [row(C, T1, Some(&h))]);
    other.close_binding(C, T2).unwrap();
    assert_eq!(rows(&s, T1B), [row(C, T1, Some(&h)), row(C, T2, None)]);
}

/// The same script on both backends gives this exact list (the test runs on each).
fn both_databases_give_equal_results(b: Backend) {
    let (_db, s, h) = world(b);
    s.bind_class("rates.example.org/z", &h, T1).unwrap();
    s.bind_class(C, &h, T1).unwrap();
    s.bind_class(C, &h, T3).unwrap();
    s.close_binding("rates.example.org/z", T2).unwrap();
    s.bind_class(D, &h, FUTURE).unwrap();
    assert_eq!(
        rows(&s, T2),
        [row(C, T1, Some(&h)), row(C, T3, Some(&h)), row(D, FUTURE, Some(&h)), row("rates.example.org/z", T2, None),]
    );
}

/// The change marker's `catalogue` counter moves when another handle binds or closes a class (and `class_bindings_from`
/// is a read: it moves nothing).
fn the_catalogue_counter_moves_on_another_handles_bind_and_close(b: Backend) {
    let (db, s, h) = world(b);
    let other = db.open_again();
    let m0 = marker(&s);
    let _ = rows(&s, T1);
    assert_eq!(marker(&s), m0, "a read moves nothing");
    other.bind_class(C, &h, T1).unwrap();
    let m1 = marker(&s);
    assert!(m1.catalogue > m0.catalogue, "a bind by another handle: {m0:?} -> {m1:?}");
    other.close_binding(C, T2).unwrap();
    let m2 = marker(&s);
    assert!(m2.catalogue > m1.catalogue, "a close by another handle: {m1:?} -> {m2:?}");
}

backends!(
    no_classes_no_rows,
    one_binding,
    bound_twice,
    a_close,
    a_bind_in_the_future,
    ordered_by_name_then_tx,
    only_class_bindings_are_listed,
    thousands_of_names,
    another_handle_is_seen,
    both_databases_give_equal_results,
    the_catalogue_counter_moves_on_another_handles_bind_and_close,
);
