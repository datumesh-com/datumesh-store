//! The rows by value (provisional; SPEC 15.13 "The rows whose value is this", 8.2; CONTRACT-where-engine.md "The store"):
//! what a store answers about a value slice, and at the keys of a list. Both backends.
//!
//! API (BRIEF-where.md, decision 2; names of the contract):
//!
//! ```text
//! // a value slice (`Slice::by_value`) in slice_values, slice_members, slice_member_hashes(_within), slice_seq,
//! // slice_changed_after, slice_definition; and
//! fn slice_departed_latest(&self, value_slice: &Slice, asof: &str) -> Result<Option<(String, String)>>;
//! fn cell_values(&self, cell_id: &str) -> Result<Vec<Scalar>>;
//! fn slice_values_at(&self, cells: &Slice, keys: &KeySet, asof: &str) -> Result<Vec<SliceValue>>;
//! fn slice_seq_at(&self, cells: &Slice, keys: &KeySet) -> Result<i64>;
//! fn slice_changed_after_at(&self, cells: &Slice, keys: &KeySet, asof: &str) -> Result<bool>;
//! // the table cell_values(fn_hash, value_type, value, cell_id), written by the database's own trigger on `versions`
//! ```
//!
//! The oracle ([`Hist`]) is the list of the versions put, worked out in Rust: a version answers from the later of its
//! recorded time and its receipt's asof; of those that answer, the latest recorded one does. Members, the time of the
//! departures, the seq and "changes later" are read off that list, and the released reads of the whole `cell` slice are
//! asked beside it (the rows by value are those of them with the value, in the same order, field by field).
//!
//! Groups: the histories of the spec's vectors; the slices other methods must not read as the whole list; another type, a
//! blob, a withdrawal; the seq that moves and the one that stays; keys of some of several open arguments; recorded times
//! apart from signed ones; a version put by plain SQL as an older program does, also a late one; the migration of a store
//! that holds versions; `slice_withdrawn_latest` mended; a random history.

#[macro_use]
mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::*;
use datumesh_core::{Cell, Manifest, Receipt, ReceiptBuilder, Scalar, Slice, Type};
use datumesh_store::{migrate, CellWrite, KeySet, Lineage, PoolOptions, SliceValue, SqliteOptions, SqliteStore};

const FIRST: &str = "0001-01-01T00:00:00.000000Z";
const END: &str = "9999-12-31T23:59:59.999999Z";
/// The migrations before this work: PostgreSQL 23, SQLite 19.
const OLD: (usize, usize) = (23, 19);

fn day(d: u32) -> String {
    format!("2026-02-{d:02}T00:00:00.000000Z")
}

fn n(x: &str) -> Scalar {
    sc(Type::Number, x)
}

fn text(x: &str) -> Scalar {
    sc(Type::String, x)
}

/// The one place that builds a key set: the names of the keyed open arguments, sorted, and the key tuples, sorted.
fn key_set(names: &[&str], keys: &[Vec<Scalar>]) -> KeySet {
    let mut keys = keys.to_vec();
    keys.sort();
    keys.dedup();
    KeySet::new(names.iter().copied(), keys).unwrap()
}

// ---- receipts ------------------------------------------------------------------------------------------------------

/// A signed version of `cell`: a value, or none (a withdrawal). The bytes and the receipt hash.
fn signed(cell: &Cell, value: Option<&Scalar>, tx: &str, asof: &str) -> Vec<u8> {
    let b = ReceiptBuilder::new()
        .cell(cell.clone())
        .valid(Default::default())
        .asof(asof)
        .tx(tx)
        .issued(asof)
        .publisher(cell.ns.clone())
        .signer_host(SLICE_HOST)
        .licence("CC0-1.0")
        .summary("A test value.");
    match value {
        Some(v) => receipt_json(&b.value(v.clone()).sign(&slice_key()).unwrap()),
        None => b.withdrawn("recorded in error").sign_withdrawal(&slice_key()).unwrap().canonical().to_vec(),
    }
}

// ---- the oracle ----------------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct Ver {
    recorded: String,
    asof: String,
    seq: i64,
    hash: String,
    /// None: a withdrawal.
    v: Option<Scalar>,
}

impl Ver {
    /// When the version begins to answer (unless a later recorded one answers then).
    fn start(&self) -> &str {
        self.recorded.as_str().max(self.asof.as_str())
    }
}

fn answering<'a>(vs: &'a [Ver], a: &str) -> Option<&'a Ver> {
    vs.iter().filter(|v| v.start() <= a).max_by(|x, y| x.recorded.cmp(&y.recorded))
}

/// The version that first answered after the last one with the value, when the cell does not have the value as of `a`.
fn departure<'a>(vs: &'a [Ver], want: &Scalar, a: &str) -> Option<&'a Ver> {
    let starts: BTreeSet<&str> = vs.iter().map(Ver::start).filter(|s| *s <= a).collect();
    let line: Vec<&Ver> = starts.iter().map(|s| answering(vs, s).unwrap()).collect();
    let last = line.iter().rposition(|v| v.v.as_ref() == Some(want))?;
    line.get(last + 1).copied()
}

#[derive(Default)]
struct Hist {
    cells: BTreeMap<String, (Cell, Vec<Ver>)>,
}

impl Hist {
    /// Puts a version through the store and notes what the store says of it.
    fn put(&mut self, s: &TStore, cell: &Cell, value: Option<Scalar>, tx: &str, asof: &str) -> String {
        let h = s.put_receipt(&signed(cell, value.as_ref(), tx, asof)).unwrap();
        s.put_version(&cell.id(), tx, &h).unwrap();
        self.note(s, cell, value, &h);
        h
    }

    /// Notes the version with receipt `h`, already in the store.
    fn note(&mut self, s: &TStore, cell: &Cell, value: Option<Scalar>, h: &str) {
        let all = s.versions(&cell.id(), FIRST, END).unwrap();
        let v = all.into_iter().find(|v| v.receipt_hash == h).expect("the version is there");
        assert_eq!(v.withdrawn, value.is_none());
        let ver = Ver { recorded: v.recorded, asof: v.asof, seq: v.seq, hash: v.receipt_hash, v: value };
        self.cells.entry(cell.id()).or_insert_with(|| (cell.clone(), Vec::new())).1.push(ver);
    }

    fn of<'a>(&'a self, inside: &'a dyn Fn(&Cell) -> bool) -> impl Iterator<Item = &'a (Cell, Vec<Ver>)> + 'a {
        self.cells.values().filter(move |(c, _)| inside(c))
    }

    /// The receipts of the rows with the value, ascending.
    fn rows(&self, inside: &dyn Fn(&Cell) -> bool, want: &Scalar, a: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .of(inside)
            .filter_map(|(_, vs)| answering(vs, a))
            .filter(|v| v.v.as_ref() == Some(want))
            .map(|v| v.hash.clone())
            .collect();
        out.sort();
        out
    }

    /// The latest tx and the latest asof of the departures, each by itself (by the recorded time, contract case 17).
    fn departed(&self, inside: &dyn Fn(&Cell) -> bool, want: &Scalar, a: &str) -> Option<(String, String)> {
        let gone: Vec<&Ver> = self.of(inside).filter_map(|(_, vs)| departure(vs, want, a)).collect();
        let tx = gone.iter().map(|v| v.recorded.clone()).max()?;
        let asof = gone.iter().map(|v| v.start().to_string()).max()?;
        Some((tx, asof))
    }

    fn ever<'a>(&'a self, inside: &'a dyn Fn(&Cell) -> bool, want: &'a Scalar) -> Vec<&'a (Cell, Vec<Ver>)> {
        self.of(inside).filter(|(_, vs)| vs.iter().any(|v| v.v.as_ref() == Some(want))).collect()
    }
}

fn by_value(cells: &Slice, v: &Scalar) -> Slice {
    Slice::by_value(cells.clone(), v.clone()).unwrap()
}

/// Everything the store says of the rows of `cells` with value `want` as of `a`, against the history.
fn check(s: &TStore, h: &Hist, cells: &Slice, inside: &dyn Fn(&Cell) -> bool, want: &Scalar, a: &str, what: &str) {
    let what = format!("{what}: value {want:?} as of {a}");
    let sl = by_value(cells, want);
    let rows = h.rows(inside, want, a);
    let hashes = |vs: &[SliceValue]| {
        let mut out: Vec<String> = vs.iter().map(|v| v.version.receipt_hash.clone()).collect();
        out.sort();
        out
    };
    let vs = s.slice_values(&sl, a).unwrap();
    assert_eq!(hashes(&vs), rows, "{what}: slice_values");
    let whole: Vec<SliceValue> = s.slice_values(cells, a).unwrap().into_iter().filter(|v| &v.value == want).collect();
    assert_eq!(vs, whole, "{what}: those of the whole list with the value, in its order, field by field");
    let ms = s.slice_members(&sl, a).unwrap();
    assert_eq!(ms.len(), vs.len(), "{what}: slice_members");
    for (m, v) in ms.iter().zip(&vs) {
        assert_eq!(m.version, v.version, "{what}: slice_members in the order of slice_values");
        let r = Receipt::from_json(&m.receipt).unwrap();
        assert_eq!((r.value(), r.cell()), (&v.value, &v.cell), "{what}");
        assert!(sl.contains(&r), "{what}: a member belongs to its slice");
    }
    for mut got in [
        s.slice_member_hashes(&sl, a, 10_000).unwrap(),
        s.slice_member_hashes_within(&sl, a, 10_000, Duration::from_secs(60)).unwrap(),
    ] {
        got.sort();
        assert_eq!(got, rows, "{what}: slice_member_hashes");
    }
    assert_eq!(s.slice_departed_latest(&sl, a).unwrap(), h.departed(inside, want, a), "{what}: slice_departed_latest");
    // The seq: the highest among ALL versions of the cells that ever had the value.
    let ever = h.ever(inside, want);
    let seq = ever.iter().flat_map(|(_, vs)| vs.iter().map(|v| v.seq)).max().unwrap_or(0);
    assert_eq!(s.slice_seq(&sl).unwrap(), seq, "{what}: slice_seq");
    // Whether time alone may change it: a wider yes is safe, a no is a promise.
    let later: BTreeSet<&str> = h.of(inside).flat_map(|(_, vs)| vs.iter().map(Ver::start)).filter(|t| *t > a).collect();
    let changed = s.slice_changed_after(&sl, a).unwrap();
    if later.iter().any(|t| h.rows(inside, want, t) != rows) {
        assert!(changed, "{what}: slice_changed_after says no, and its rows are others later");
    }
    if !ever.iter().any(|(_, vs)| vs.iter().any(|v| v.start() > a)) {
        assert!(!changed, "{what}: slice_changed_after says yes, and no version of a row that ever had it is to come");
    }
}

/// The reads at the keys of some open arguments, against the history and the released reads of the whole list.
fn check_at(
    s: &TStore,
    h: &Hist,
    cells: &Slice,
    inside: &dyn Fn(&Cell) -> bool,
    names: &[&str],
    keys: &[Vec<Scalar>],
    a: &str,
) {
    let what = format!("at {names:?} {keys:?} as of {a}");
    let set = key_set(names, keys);
    let key_of = |c: &Cell| -> Vec<Scalar> { names.iter().map(|k| c.args[*k].scalar().unwrap().clone()).collect() };
    let at = |c: &Cell| inside(c) && keys.contains(&key_of(c));
    let whole: Vec<SliceValue> =
        s.slice_values(cells, a).unwrap().into_iter().filter(|v| keys.contains(&key_of(&v.cell))).collect();
    assert_eq!(s.slice_values_at(cells, &set, a).unwrap(), whole, "{what}: slice_values_at");
    let live = h.of(&at).filter_map(|(_, vs)| answering(vs, a)).filter(|v| v.v.is_some()).count();
    assert_eq!(whole.len(), live, "{what}: and the history says so");
    let seq = h.of(&at).flat_map(|(_, vs)| vs.iter().map(|v| v.seq)).max().unwrap_or(0);
    assert_eq!(s.slice_seq_at(cells, &set).unwrap(), seq, "{what}: slice_seq_at");
    let later = h.of(&at).any(|(_, vs)| vs.iter().any(|v| v.start() > a));
    assert_eq!(s.slice_changed_after_at(cells, &set, a).unwrap(), later, "{what}: slice_changed_after_at");
}

fn all(_: &Cell) -> bool {
    true
}

// ---- the world -----------------------------------------------------------------------------------------------------

/// `date(id: string)`, recorded: numbers stand for days.
fn dates(s: &TStore) -> String {
    s.put_descriptor(&stored_descriptor(&[("id", Type::String)], "date")).unwrap()
}

fn row(h: &str, id: &str) -> Cell {
    slice_cell("date", h, &[("id", text(id))])
}

fn every_row(h: &str) -> Slice {
    slice(&format!(r#"{{"args":{{"id":"*"}},"fn":"date","fn_hash":"{h}","ns":"{SLICE_HOST}"}}"#))
}

// ---- the histories of the vectors ----------------------------------------------------------------------------------

/// A version: row, value (0: a withdrawal), day of its tx, day of its asof.
type V = (&'static str, u32, u32, u32);

/// `formula-eval/where-*` (branch `where`), copied by hand: the versions in the order recorded, the as-of, the rows of
/// value 1 and the time of its departures `(tx, asof)`.
#[allow(clippy::type_complexity)]
const HISTORIES: [(&str, &[V], u32, &[&str], Option<(u32, u32)>); 17] = [
    ("two-of-three", &[("a", 1, 1, 1), ("b", 1, 2, 2), ("c", 2, 3, 3)], 28, &["a", "b"], None),
    ("came-in", &[("a", 1, 1, 1), ("b", 2, 2, 2), ("b", 1, 3, 3)], 28, &["a", "b"], None),
    ("left", &[("a", 1, 1, 1), ("b", 1, 2, 2), ("a", 2, 3, 3)], 28, &["b"], Some((3, 3))),
    ("left-empty", &[("a", 1, 1, 1), ("a", 2, 3, 3)], 28, &[], Some((3, 3))),
    ("left-before-asof", &[("a", 1, 1, 1), ("a", 2, 3, 3)], 2, &["a"], None),
    ("none", &[("a", 2, 1, 1), ("a", 3, 4, 4)], 28, &[], None),
    ("came-back", &[("a", 1, 1, 1), ("a", 2, 2, 2), ("a", 1, 3, 3)], 28, &["a"], None),
    ("signed-ahead", &[("a", 1, 1, 1), ("a", 2, 3, 5)], 4, &["a"], None),
    ("signed-ahead-has-come", &[("a", 1, 1, 1), ("a", 2, 3, 5)], 28, &[], Some((3, 5))),
    ("overtaken", &[("a", 1, 1, 1), ("a", 2, 2, 5), ("a", 1, 3, 3)], 28, &["a"], None),
    ("departure-replaced", &[("a", 1, 1, 1), ("a", 2, 2, 5), ("a", 3, 3, 5)], 28, &[], Some((3, 5))),
    (
        "departure-is-the-first-after",
        &[("a", 1, 1, 1), ("a", 2, 2, 2), ("a", 3, 3, 3), ("a", 2, 4, 4)],
        28,
        &[],
        Some((2, 2)),
    ),
    ("departure-recorded-again", &[("a", 1, 1, 1), ("a", 2, 2, 2), ("a", 2, 3, 3)], 28, &[], Some((2, 2))),
    (
        "left-twice",
        &[("a", 1, 1, 1), ("a", 2, 2, 2), ("a", 1, 3, 3), ("a", 3, 4, 4), ("a", 2, 5, 5)],
        28,
        &[],
        Some((4, 4)),
    ),
    ("two-departures", &[("a", 1, 1, 1), ("b", 1, 2, 2), ("a", 2, 3, 5), ("b", 2, 4, 4)], 28, &[], Some((4, 5))),
    ("withdrawn", &[("a", 1, 1, 1), ("b", 1, 2, 2), ("a", 0, 4, 4)], 28, &["b"], Some((4, 4))),
    ("withdrawn-after-leaving", &[("a", 1, 1, 1), ("a", 2, 2, 2), ("a", 0, 4, 4)], 28, &[], Some((2, 2))),
];

fn the_histories_of_the_vectors(b: Backend) {
    for (name, versions, a, rows, departed) in HISTORIES {
        let db = TestDb::migrated(b);
        let s = slice_store(&db);
        let h = dates(&s);
        let mut hist = Hist::default();
        for (id, v, t, asof) in versions {
            let v = (*v > 0).then(|| n(&v.to_string()));
            hist.put(&s, &row(&h, id), v, &day(*t), &day(*asof));
        }
        let sl = by_value(&every_row(&h), &n("1"));
        let got: Vec<String> = s
            .slice_values(&sl, &day(a))
            .unwrap()
            .iter()
            .map(|v| v.cell.args["id"].scalar().unwrap().lexical().to_string())
            .collect();
        assert_eq!(got, rows, "{name}: the rows");
        assert_eq!(
            s.slice_departed_latest(&sl, &day(a)).unwrap(),
            departed.map(|(t, asof)| (day(t), day(asof))),
            "{name}: the time of the departures"
        );
        // The history says the same, for every value and at every time.
        for v in ["1", "2", "3", "4"] {
            for d in 1..=6 {
                check(&s, &hist, &every_row(&h), &all, &n(v), &day(d), name);
            }
            check(&s, &hist, &every_row(&h), &all, &n(v), FIRST, name);
            check(&s, &hist, &every_row(&h), &all, &n(v), END, name);
        }
    }
}

fn an_empty_store_and_a_malformed_instant(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    check(&s, &Hist::default(), &every_row(&h), &all, &n("1"), END, "nothing recorded");
    let sl = by_value(&every_row(&h), &n("1"));
    let keys = key_set(&["id"], &[vec![text("a")]]);
    use datumesh_core::ErrorCode::CanonInstant;
    assert_eq!(s.slice_values(&sl, "x").unwrap_err().code(), Some(CanonInstant));
    assert_eq!(s.slice_departed_latest(&sl, "x").unwrap_err().code(), Some(CanonInstant));
    assert_eq!(s.slice_changed_after(&sl, "x").unwrap_err().code(), Some(CanonInstant));
    assert_eq!(s.slice_values_at(&every_row(&h), &keys, "x").unwrap_err().code(), Some(CanonInstant));
    assert_eq!(s.slice_changed_after_at(&every_row(&h), &keys, "x").unwrap_err().code(), Some(CanonInstant));
    assert_eq!(s.cell_values(&row(&h, "a").id()).unwrap(), Vec::<Scalar>::new());
}

// ---- which cells are of the slice ----------------------------------------------------------------------------------

/// Other functions with the value: another hash, another name with the same hash, another namespace, and a row outside the
/// range. A table keyed by function hash alone holds the second and the third too.
fn rows_of_another_function_name_or_namespace_are_none(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let other = s.put_descriptor(&stored_descriptor(&[("id", Type::String)], "another date")).unwrap();
    let mut hist = Hist::default();
    hist.put(&s, &row(&h, "b"), Some(n("1")), &day(1), &day(1));
    let due = slice_cell("due", &h, &[("id", text("b"))]);
    let mut sub = row(&h, "b");
    sub.ns = format!("{SLICE_HOST}/sub");
    let mut strangers = Hist::default();
    for (i, c) in [row(&other, "b"), due, sub].iter().enumerate() {
        // Later than the row itself, so that a seq or a time taken from them would show.
        let d = 2 + i as u32;
        strangers.put(&s, c, Some(n("1")), &day(d), &day(d));
        strangers.put(&s, c, Some(n("2")), &day(d + 5), &day(d + 5));
    }
    for v in ["1", "2"] {
        for a in [&day(1), &day(6), &day(20)] {
            check(&s, &hist, &every_row(&h), &all, &n(v), a, "strangers");
        }
        assert_eq!(s.slice_departed_latest(&by_value(&every_row(&h), &n(v)), &day(20)).unwrap(), None);
    }
    // A range of the key: outside it nothing counts, not for a row, a departure, the seq or a change to come.
    hist.put(&s, &row(&h, "x"), Some(n("1")), &day(10), &day(10));
    hist.put(&s, &row(&h, "x"), Some(n("2")), &day(11), &day(12));
    let ranged = slice(&format!(
        r#"{{"args":{{"id":{{"hi":"c","lo":"a","type":"string"}}}},"fn":"date","fn_hash":"{h}","ns":"{SLICE_HOST}"}}"#
    ));
    let inside = |c: &Cell| ("a"..="c").contains(&c.args["id"].scalar().unwrap().lexical());
    for v in ["1", "2"] {
        for a in [&day(1), &day(10), &day(11), &day(20)] {
            check(&s, &hist, &ranged, &inside, &n(v), a, "a range");
            check(&s, &hist, &every_row(&h), &all, &n(v), a, "every row");
        }
    }
}

/// Text, number, truth value and date that read the same are other values; a string of the most bytes there may be; a blob
/// and a withdrawal are none.
fn the_type_counts_and_a_blob_and_a_withdrawal_are_no_value(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    // 1,024 bytes that do not compress: characters of four bytes, in no order.
    let long: String = (0..256u32).map(|i| char::from_u32(0x2_0000 + (i * 7919) % 0xA000).unwrap()).collect();
    assert_eq!(long.len(), 1024);
    let blob = sc(Type::Blob, &format!("{}:17:text/plain", "a".repeat(64)));
    let values = [
        n("1"),
        text("1"),
        text("2026-03-01"),
        sc(Type::Date, "2026-03-01"),
        text("true"),
        sc(Type::Boolean, "true"),
        sc(Type::Boolean, "false"),
        text(""),
        text("%_'\"\\ x"),
        text(&long),
    ];
    for (i, v) in values.iter().enumerate() {
        hist.put(&s, &row(&h, &format!("r{i}")), Some(v.clone()), &day(1), &day(1));
    }
    hist.put(&s, &row(&h, "blob"), Some(blob.clone()), &day(1), &day(1));
    for v in &values {
        check(&s, &hist, &every_row(&h), &all, v, &day(2), "every type");
        assert_eq!(s.slice_values(&by_value(&every_row(&h), v), &day(2)).unwrap().len(), 1, "{v:?}");
    }
    // The row of each moves on: to a blob, and to nothing.
    for (i, v) in values.iter().enumerate() {
        let to = (i % 2 == 0).then(|| blob.clone());
        hist.put(&s, &row(&h, &format!("r{i}")), to, &day(3), &day(3));
        check(&s, &hist, &every_row(&h), &all, v, &day(4), "left for a blob or withdrawn");
        assert_eq!(s.cell_values(&row(&h, &format!("r{i}")).id()).unwrap(), std::slice::from_ref(v), "{v:?}");
    }
    assert_eq!(s.cell_values(&row(&h, "blob").id()).unwrap(), Vec::<Scalar>::new());
    assert_eq!(db.count("cell_values"), values.len() as i64, "no row for a blob or a withdrawal");
}

/// `cell_values`: every value a version of the cell recorded, each once; a receipt that is no version records none.
fn the_values_a_cell_ever_had(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    let a = row(&h, "a");
    let values = || -> BTreeSet<Scalar> {
        let got = s.cell_values(&a.id()).unwrap();
        let set: BTreeSet<Scalar> = got.iter().cloned().collect();
        assert_eq!(set.len(), got.len(), "each once: {got:?}");
        set
    };
    let r = s.put_receipt(&signed(&a, Some(&n("9")), &day(1), &day(1))).unwrap();
    assert!(values().is_empty(), "a receipt without a version");
    s.put_computed(&a.id(), &day(1), &r).unwrap();
    assert!(values().is_empty(), "a computed version");
    hist.put(&s, &a, Some(n("1")), &day(2), &day(2));
    hist.put(&s, &a, Some(n("2")), &day(3), &day(20));
    assert_eq!(values(), BTreeSet::from([n("1"), n("2")]), "also one that does not answer yet");
    hist.put(&s, &a, Some(n("1")), &day(4), &day(4));
    hist.put(&s, &a, Some(n("1")), &day(5), &day(5));
    hist.put(&s, &a, None, &day(6), &day(6));
    hist.put(&s, &a, Some(text("1")), &day(7), &day(7));
    assert_eq!(values(), BTreeSet::from([n("1"), n("2"), text("1")]));
    // The table's columns, as the contract names them.
    let rows = db.texts("SELECT fn_hash, value_type, value, cell_id FROM cell_values ORDER BY value_type, value");
    let want: Vec<Vec<String>> = [("number", "1"), ("number", "2"), ("string", "1")]
        .iter()
        .map(|(t, v)| vec![h.clone(), t.to_string(), v.to_string(), a.id()])
        .collect();
    assert_eq!(rows, want);
    // Several versions in one write, of one cell and of two.
    let (c, d) = (row(&h, "c"), row(&h, "d"));
    let items = [(&c, "1", 8), (&c, "3", 9), (&d, "3", 8)]
        .map(|(x, v, t)| (x, v, signed(x, Some(&n(v)), &day(t), &day(t)), day(t), x.id()));
    let writes: Vec<CellWrite<'_>> =
        items.iter().map(|(_, _, r, t, id)| CellWrite::new(r, Some((id.as_str(), t.as_str())))).collect();
    let hashes = s.put_cells(&writes).unwrap();
    for ((x, v, ..), h) in items.iter().zip(&hashes) {
        hist.note(&s, x, Some(n(v)), h);
    }
    for v in ["1", "2", "3"] {
        for t in [&day(4), &day(8), &day(9), &day(20)] {
            check(&s, &hist, &every_row(&h), &all, &n(v), t, "put together");
        }
    }
}

/// The one number that says "nothing changed" (contract, "The store"): it moves when a row comes in, leaves, is withdrawn
/// or recorded again, and stays when a row moves between two other days that it was never on this one.
fn the_seq_moves_with_the_rows_and_stays_for_a_move_elsewhere(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    let sl = by_value(&every_row(&h), &n("1"));
    let mut last = 0;
    let mut step =
        |s: &TStore, hist: &mut Hist, id: &str, v: Option<&str>, d: u32, asof: u32, moves: bool, why: &str| {
            hist.put(s, &row(&h, id), v.map(n), &day(d), &day(asof));
            let q = s.slice_seq(&sl).unwrap();
            assert_eq!(q > last, moves, "{why}: {last} -> {q}");
            assert!(q >= last, "{why}");
            last = q;
        };
    step(&s, &mut hist, "a", Some("2"), 1, 1, false, "a row of another day");
    step(&s, &mut hist, "a", Some("3"), 2, 2, false, "between two other days");
    step(&s, &mut hist, "b", Some("1"), 2, 2, true, "a new row");
    step(&s, &mut hist, "a", Some("1"), 3, 3, true, "it comes in");
    step(&s, &mut hist, "a", Some("1"), 4, 4, true, "recorded again");
    step(&s, &mut hist, "a", Some("2"), 5, 5, true, "it leaves");
    step(&s, &mut hist, "a", Some("2"), 6, 6, true, "a row that was once there: the number may only be too high");
    step(&s, &mut hist, "b", None, 7, 7, true, "withdrawn");
    step(&s, &mut hist, "c", Some("1"), 8, 20, true, "signed ahead, before it answers");
    step(&s, &mut hist, "d", Some("4"), 9, 9, false, "a new row of another day");
    for a in [1, 5, 9, 20] {
        check(&s, &hist, &every_row(&h), &all, &n("1"), &day(a), "the seq");
    }
    // The function's seq is the quick check before it, and bounds it.
    assert!(s.fn_seq(&h).unwrap() >= s.slice_seq(&sl).unwrap());
}

/// A method that does not know the value slice refuses it; none reads it as the whole list (contract, "The store").
fn no_method_reads_a_value_slice_as_its_whole_list(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    hist.put(&s, &row(&h, "a"), Some(n("1")), &day(1), &day(1));
    hist.put(&s, &row(&h, "b"), Some(n("2")), &day(2), &day(2));
    hist.put(&s, &row(&h, "c"), Some(n("2")), &day(3), &day(3));
    hist.put(&s, &row(&h, "c"), None, &day(4), &day(4));
    let sl = by_value(&every_row(&h), &n("1"));
    let ids = |r: datumesh_store::Result<Vec<SliceValue>>| {
        r.ok().map(|vs| vs.iter().map(|v| v.version.cell_id.clone()).collect::<Vec<_>>())
    };
    let right = Some(vec![row(&h, "a").id()]);
    for (what, got) in [
        ("slice_values_limit", ids(s.slice_values_limit(&sl, &day(9), 100))),
        ("slice_values_page", ids(s.slice_values_page(&sl, &day(9), None, 100))),
        ("slice_page", ids(s.slice_page(&sl, &day(9), None, 100))),
    ] {
        assert!(got.is_none() || got == right, "{what}: {got:?}");
    }
    // The withdrawn row was never of value 1.
    assert!(!matches!(s.slice_withdrawn_latest(&sl, &day(9)), Ok(Some(_))), "slice_withdrawn_latest");
    // No computed cell of the function is of value 1.
    let r = s.put_receipt(&signed(&row(&h, "z"), Some(&n("2")), &day(5), &day(5))).unwrap();
    s.put_computed(&row(&h, "z").id(), &day(5), &r).unwrap();
    assert!(!matches!(s.computed_cells(&sl, &day(9), 100), Ok(c) if !c.is_empty()), "computed_cells");
}

/// Its definition, its manifest and its member-set row are kept under its own id, never under its cells'.
fn its_definition_and_manifest_are_its_own(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    let ha = hist.put(&s, &row(&h, "a"), Some(n("1")), &day(1), &day(1));
    let (whole, sl) = (every_row(&h), by_value(&every_row(&h), &n("1")));
    assert!(s.put_slice_definition(&sl).unwrap());
    assert_eq!(s.slice_definition(sl.id()).unwrap(), Some(sl.clone()));
    assert_eq!(s.slice_definition(whole.id()).unwrap(), None);
    assert!(s.put_slice_definition(&whole).unwrap());
    assert!(!s.put_slice_definition(&sl).unwrap(), "once");
    assert_eq!(s.slice_definition(sl.id()).unwrap().unwrap().value_part(), Some((&whole, &n("1"))));
    // The day's one row is every row there is: the same members, two entries.
    let (m, w) = (Manifest::new(sl, vec![ha.clone()]).unwrap(), Manifest::new(whole, vec![ha]).unwrap());
    assert_eq!(s.put_manifest(&m.canonical()).unwrap(), m.entry());
    assert_eq!(s.manifest(&m.entry()).unwrap().into_owned(), m.canonical());
    assert!(s.manifest(&w.entry()).is_none());
    let set = datumesh_store::MemberSet::from_manifest(&m, Some(&day(1)), &day(1));
    assert!(s.put_member_set(&set).unwrap());
    let got = s.member_set(&m.entry()).unwrap().unwrap();
    assert_eq!((got.fn_hash.as_str(), got.slice.clone()), (h.as_str(), m.slice().canonical()));
    assert!(s.member_set(&w.entry()).unwrap().is_none());
}

// ---- at the keys of a list -----------------------------------------------------------------------------------------

/// `line(book: string, doc: string, no: number)`: several open arguments.
fn lines(s: &TStore) -> String {
    let args = [("book", Type::String), ("doc", Type::String), ("no", Type::Number)];
    s.put_descriptor(&stored_descriptor(&args, "line")).unwrap()
}

fn line(h: &str, book: &str, doc: &str, no: &str) -> Cell {
    slice_cell("line", h, &[("book", text(book)), ("doc", text(doc)), ("no", n(no))])
}

fn line_slice(h: &str, book: &str, doc: &str, no: &str) -> Slice {
    slice(&format!(
        r#"{{"args":{{"book":{book},"doc":{doc},"no":{no}}},"fn":"line","fn_hash":"{h}","ns":"{SLICE_HOST}"}}"#
    ))
}

fn at_the_keys_of_some_of_several_open_arguments(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = lines(&s);
    let mut hist = Hist::default();
    let any = r#""*""#;
    let mut d = 0;
    // Two books; the documents of one are there in the other too. Number keys 9 and 10 do not sort as texts do.
    for (book, doc, no) in [
        ("x", "d1", "9"),
        ("x", "d1", "10"),
        ("x", "d2", "9"),
        ("x", "d3", "10"),
        ("y", "d1", "9"),
        ("y", "d2", "11"),
        ("x", "d", "19"),
    ] {
        d += 1;
        hist.put(&s, &line(&h, book, doc, no), Some(n(&d.to_string())), &day(d), &day(d));
    }
    // Another name with the same hash, at a listed key.
    let mut strangers = Hist::default();
    let other = slice_cell("lines", &h, &[("book", text("x")), ("doc", text("d1")), ("no", n("9"))]);
    strangers.put(&s, &other, Some(n("77")), &day(9), &day(9));
    let whole = line_slice(&h, any, any, any);
    let x = line_slice(&h, r#"{"type":"string","value":"x"}"#, any, any);
    let ranged = line_slice(&h, any, r#"{"hi":"d2","lo":"d1","type":"string"}"#, any);
    let of_x = |c: &Cell| c.args["book"].scalar().unwrap() == &text("x");
    let in_range = |c: &Cell| ("d1"..="d2").contains(&c.args["doc"].scalar().unwrap().lexical());
    let look = |hist: &Hist, a: &str| {
        for keys in [
            vec![],
            vec![vec![text("d1")]],
            vec![vec![text("d1")], vec![text("d2")]],
            vec![vec![text("d2")], vec![text("nothing here")]],
            vec![vec![text("d1")], vec![text("d3")]],
        ] {
            check_at(&s, hist, &whole, &all, &["doc"], &keys, a);
            check_at(&s, hist, &x, &of_x, &["doc"], &keys, a);
            // d3 is outside the range: left out, not an error.
            check_at(&s, hist, &ranged, &in_range, &["doc"], &keys, a);
        }
        check_at(&s, hist, &whole, &all, &["no"], &[vec![n("9")], vec![n("10")]], a);
        check_at(&s, hist, &x, &of_x, &["doc", "no"], &[vec![text("d1"), n("10")], vec![text("d2"), n("9")]], a);
        // The tuples are pairs: d1 with 10 and d3 with 9 are not d1 with 9 or d3 with 10.
        check_at(&s, hist, &x, &of_x, &["doc", "no"], &[vec![text("d1"), n("10")], vec![text("d3"), n("9")]], a);
        check_at(
            &s,
            hist,
            &whole,
            &all,
            &["book", "doc", "no"],
            &[vec![text("y"), text("d2"), n("11")], vec![text("x"), text("d2"), n("11")]],
            a,
        );
    };
    look(&hist, &day(3));
    look(&hist, &day(28));
    // A new line of a listed document (contract case 8): found by the key, though no list of cells holds it.
    let at_d1 = key_set(&["doc"], &[vec![text("d1")]]);
    let (before, seq) = (s.slice_values_at(&x, &at_d1, END).unwrap().len(), s.slice_seq_at(&x, &at_d1).unwrap());
    hist.put(&s, &line(&h, "x", "d1", "12"), Some(n("50")), &day(10), &day(10));
    assert_eq!(s.slice_values_at(&x, &at_d1, END).unwrap().len(), before + 1, "a new line of a listed document");
    let after = s.slice_seq_at(&x, &at_d1).unwrap();
    assert!(after > seq);
    // What is not at the keys does not move the number: another document, another book.
    hist.put(&s, &line(&h, "x", "d2", "12"), Some(n("51")), &day(11), &day(11));
    hist.put(&s, &line(&h, "y", "d1", "9"), Some(n("52")), &day(12), &day(12));
    assert_eq!(s.slice_seq_at(&x, &at_d1).unwrap(), after, "not read, not counted");
    // Withdrawn, signed ahead.
    hist.put(&s, &line(&h, "x", "d1", "9"), None, &day(13), &day(13));
    assert!(s.slice_seq_at(&x, &at_d1).unwrap() > after, "a withdrawal at a listed key");
    hist.put(&s, &line(&h, "x", "d1", "10"), Some(n("53")), &day(14), &day(20));
    for a in [3, 10, 13, 14, 19, 20, 28] {
        look(&hist, &day(a));
    }
    // And the rows by value of a slice with several open arguments, one bound, one ranged.
    for v in ["1", "2", "50", "53", "77"] {
        for a in [&day(3), &day(14), &day(28)] {
            check(&s, &hist, &whole, &all, &n(v), a, "whole");
            check(&s, &hist, &x, &of_x, &n(v), a, "bound");
            check(&s, &hist, &ranged, &in_range, &n(v), a, "ranged");
        }
    }
}

/// More keys than a statement takes parameters easily: the same answer.
fn many_keys(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    for i in 0..40 {
        hist.put(&s, &row(&h, &format!("k{}", i * 97)), Some(n(&(i % 3).to_string())), &day(1), &day(1));
    }
    let keys: Vec<Vec<Scalar>> = (0..3_000).map(|i| vec![text(&format!("k{i}"))]).collect();
    check_at(&s, &hist, &every_row(&h), &all, &["id"], &keys, &day(2));
}

// ---- recorded times ------------------------------------------------------------------------------------------------

#[derive(Clone)]
struct Clock(Arc<Mutex<String>>);

impl Clock {
    fn at(t: &str) -> Clock {
        Clock(Arc::new(Mutex::new(t.to_string())))
    }
    fn set(&self, t: &str) {
        *self.0.lock().unwrap() = t.to_string();
    }
    fn f(&self) -> datumesh_store::RecordingClock {
        let c = self.0.clone();
        Arc::new(move || c.lock().unwrap().clone())
    }
}

/// A store of `db` recording at `clock`.
fn rec_store(db: &TestDb, clock: &Clock) -> TStore {
    let s = match db.backend {
        Backend::Pg => {
            TStore(Arc::new(db.pg().bare_store_with(PoolOptions::new().max_size(4).recording_clock(clock.f()))))
        }
        Backend::Sqlite => TStore(Arc::new(
            SqliteStore::open_with(&db.lite().path, SqliteOptions::new().max_size(4).recording_clock(clock.f()))
                .unwrap(),
        )),
    };
    s.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
    s
}

/// Contract case 17: a departure is found by the recorded time, and gives it, never the signed one.
fn a_departure_has_the_time_it_was_recorded(b: Backend) {
    let db = TestDb::migrated(b);
    let clock = Clock::at(&day(1));
    let s = rec_store(&db, &clock);
    let h = dates(&s);
    let sl = by_value(&every_row(&h), &n("1"));
    let mut hist = Hist::default();
    hist.put(&s, &row(&h, "a"), Some(n("1")), &day(1), &day(1));
    // Signed on the 2nd, recorded on the 8th.
    clock.set(&day(8));
    hist.put(&s, &row(&h, "a"), Some(n("2")), &day(2), &day(2));
    assert_eq!(s.slice_departed_latest(&sl, &day(5)).unwrap(), None, "not here yet: the row still has the value");
    assert_eq!(s.slice_values(&sl, &day(5)).unwrap().len(), 1);
    assert!(s.slice_changed_after(&sl, &day(5)).unwrap(), "and its departure is to come");
    assert_eq!(s.slice_departed_latest(&sl, &day(9)).unwrap(), Some((day(8), day(8))), "recorded, not signed");
    // Recorded on the 10th to answer from the 12th: the later of the two is when it answers.
    clock.set(&day(9));
    hist.put(&s, &row(&h, "b"), Some(n("1")), &day(9), &day(9));
    clock.set(&day(10));
    hist.put(&s, &row(&h, "b"), None, &day(10), &day(12));
    assert_eq!(s.slice_departed_latest(&sl, &day(11)).unwrap(), Some((day(8), day(8))));
    assert_eq!(s.slice_departed_latest(&sl, &day(12)).unwrap(), Some((day(10), day(12))));
    for a in 1..=13 {
        for v in ["1", "2"] {
            check(&s, &hist, &every_row(&h), &all, &n(v), &day(a), "recorded later than signed");
        }
    }
}

// ---- an older program, and a late version --------------------------------------------------------------------------

/// The statement a program before this work writes a version with: it names no value (contract case 25).
fn old_statement(db: &TestDb, cell: &Cell, tx: &str, hash: &str) -> Result<(), String> {
    let id = cell.id();
    db.exec(db.pick(
        &format!(
            "INSERT INTO versions (cell_id, tx, tx_at, receipt_hash, recorded)
             VALUES ('{id}', '{tx}', '{tx}'::text::timestamptz, '{hash}', '{tx}')"
        ),
        &format!(
            "INSERT INTO versions (cell_id, tx, receipt_hash, recorded, seq)
             VALUES ('{id}', '{tx}', '{hash}', '{tx}', (SELECT coalesce(max(seq), 0) + 1 FROM versions))"
        ),
    ))
}

fn a_version_written_by_an_older_program_is_found(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    hist.put(&s, &row(&h, "a"), Some(n("1")), &day(1), &day(1));
    let blob = sc(Type::Blob, &format!("{}:17:text/plain", "a".repeat(64)));
    // Moves, a new row, a withdrawal, a blob: by the old store's statement and by one that names the least there is.
    let writes: [(&str, Option<Scalar>, u32); 8] = [
        ("a", Some(n("2")), 2),
        ("b", Some(n("1")), 3),
        ("c", Some(text("1")), 4),
        ("a", Some(n("1")), 5),
        ("b", None, 6),
        ("d", Some(blob), 7),
        ("b", Some(n("3")), 8),
        ("a", Some(n("3")), 9),
    ];
    for (i, (id, v, d)) in writes.into_iter().enumerate() {
        let c = row(&h, id);
        let r = s.put_receipt(&signed(&c, v.as_ref(), &day(d), &day(d))).unwrap();
        if i % 2 == 0 {
            old_statement(&db, &c, &day(d), &r).unwrap();
        } else {
            db.raw_version(&c.id(), &day(d), &r).unwrap();
        }
        hist.note(&s, &c, v, &r);
        for v in [n("1"), n("2"), n("3"), text("1")] {
            check(&s, &hist, &every_row(&h), &all, &v, &day(d), "plain SQL");
            check(&s, &hist, &every_row(&h), &all, &v, &day(d - 1), "plain SQL, a day before");
        }
    }
    assert_eq!(db.count("cell_values"), 6, "a: 1 2 3; b: 1 3; c: the text");
}

/// A version recorded BETWEEN two others of its cell (contract case 4; vectors where-late-visit, -late-visit-then,
/// -before-a-late-visit). No store of today takes one: the order trigger is taken away first, as another store may have none.
fn a_visit_recorded_late(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let a = row(&h, "a");
    let mut hist = Hist::default();
    hist.put(&s, &a, Some(n("2")), &day(1), &day(1));
    hist.put(&s, &a, Some(n("3")), &day(4), &day(4));
    let sl = by_value(&every_row(&h), &n("1"));
    check(&s, &hist, &every_row(&h), &all, &n("1"), &day(28), "before");
    let seq = s.slice_seq(&sl).unwrap();
    let r = s.put_receipt(&signed(&a, Some(&n("1")), &day(2), &day(2))).unwrap();
    old_statement(&db, &a, &day(2), &r).expect_err("today's order trigger refuses it");
    db.exec(db.pick("ALTER TABLE versions DISABLE TRIGGER versions_in_order", "DROP TRIGGER versions_in_order"))
        .unwrap();
    old_statement(&db, &a, &day(2), &r).unwrap();
    hist.note(&s, &a, Some(n("1")), &r);
    // As of now the row answers what it did; it was there from the 2nd to the 4th, and its departure counts.
    assert_eq!(s.slice_values(&sl, &day(28)).unwrap(), Vec::<SliceValue>::new());
    assert_eq!(s.slice_departed_latest(&sl, &day(28)).unwrap(), Some((day(4), day(4))));
    assert_eq!(s.slice_values(&sl, &day(3)).unwrap().len(), 1);
    assert!(s.slice_seq(&sl).unwrap() > seq, "the number moves though the row answers what it did");
    for v in ["1", "2", "3"] {
        for d in 1..=5 {
            check(&s, &hist, &every_row(&h), &all, &n(v), &day(d), "a late visit");
        }
    }
}

// ---- the migration -------------------------------------------------------------------------------------------------

fn migrate_to(db: &TestDb, b: Backend, up_to: usize) {
    let old: Vec<&migrate::Migration> = match b {
        Backend::Pg => migrate::MIGRATIONS[..up_to].iter().collect(),
        Backend::Sqlite => migrate::sqlite::MIGRATIONS[..up_to].iter().collect(),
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
}

fn apply_rest(db: &TestDb, b: Backend) -> Vec<u32> {
    match b {
        Backend::Pg => migrate::apply(&db.pg().bare_store()).unwrap(),
        Backend::Sqlite => migrate::sqlite::apply(&db.lite().store_with(SqliteOptions::new())).unwrap(),
    }
}

/// A store that already holds versions: every value they recorded is found afterwards, not the latest alone, and the table
/// is what it would have been had the versions been written after the migration.
fn a_store_that_holds_versions_is_migrated(b: Backend) {
    let old = if b == Backend::Pg { OLD.0 } else { OLD.1 };
    let db = TestDb::empty(b);
    migrate_to(&db, b, old);
    let s = slice_store(&db);
    let h = dates(&s);
    let long = "é".repeat(512);
    let blob = sc(Type::Blob, &format!("{}:17:text/plain", "a".repeat(64)));
    let history: Vec<(&str, Option<Scalar>, u32, u32)> = vec![
        ("a", Some(n("1")), 1, 1),
        ("b", Some(n("1")), 1, 1),
        ("a", Some(n("2")), 2, 2),
        ("c", Some(text("1")), 2, 2),
        ("a", Some(n("3")), 3, 3),
        ("b", None, 4, 4),
        ("d", Some(blob), 4, 4),
        ("e", Some(text(&long)), 4, 4),
        ("c", Some(n("1")), 5, 20),
    ];
    let write = |db: &TestDb, s: &TStore| {
        let mut out = Vec::new();
        for (id, v, t, asof) in &history {
            let c = row(&h, id);
            let r = s.put_receipt(&signed(&c, v.as_ref(), &day(*t), &day(*asof))).unwrap();
            old_statement(db, &c, &day(*t), &r).unwrap();
            out.push((c, v.clone(), r));
        }
        out
    };
    let written = write(&db, &s);
    // A computed version of a cell of the function records no value.
    let z = row(&h, "z");
    let r = s.put_receipt(&signed(&z, Some(&n("1")), &day(5), &day(5))).unwrap();
    s.put_computed(&z.id(), &day(5), &r).unwrap();
    drop(s);
    assert_eq!(apply_rest(&db, b).first(), Some(&(old as u32 + 1)), "the migration after the last one there was");
    let s = db.store();
    let mut hist = Hist::default();
    for (c, v, r) in &written {
        hist.note(&s, c, v.clone(), r);
    }
    let look = |hist: &Hist| {
        for v in [n("1"), n("2"), n("3"), n("4"), text("1"), text(&long)] {
            for a in [1, 2, 3, 4, 19, 20, 28] {
                check(&s, hist, &every_row(&h), &all, &v, &day(a), "migrated");
            }
        }
    };
    look(&hist);
    assert_eq!(s.cell_values(&z.id()).unwrap(), Vec::<Scalar>::new());
    let table = "SELECT fn_hash, value_type, value, cell_id FROM cell_values ORDER BY cell_id, value_type, value";
    let fresh = TestDb::migrated(b);
    let f = slice_store(&fresh);
    assert_eq!(dates(&f), h);
    write(&fresh, &f);
    assert_eq!(db.texts(table), fresh.texts(table), "filled as it would have been written");
    assert_eq!(db.texts(table).len(), 7, "a: 1 2 3; b: 1; c: the text and 1; e: its text; no blob");
    // Versions written afterwards, on a cell that was there and on a new one.
    hist.put(&s, &row(&h, "a"), Some(n("1")), &day(6), &day(6));
    hist.put(&s, &row(&h, "f"), Some(n("4")), &day(7), &day(7));
    look(&hist);
}

// ---- the marks of an older program ------------------------------------------------------------------------------------

/// What a check of a figure over function `h` is judged by, now and as of times before, at and after every write of the
/// tests below: the function's order number and recorded time, from `high_water` and from `standing`.
fn marks(s: &TStore, h: &str) -> Vec<(String, i64, String)> {
    let l = Lineage { fns: vec![h.to_string()], hosts: vec![SLICE_HOST.to_string()], ..Lineage::default() };
    let now = s.high_water(&l, None).unwrap();
    let mut out = vec![("now".to_string(), now.fn_seq, now.fn_recorded)];
    let mut times = vec![FIRST.to_string(), END.to_string()];
    for d in 1..=25 {
        times.push(day(d));
        times.push(format!("2026-02-{d:02}T12:00:00.000000Z"));
    }
    for a in times {
        let hw = s.high_water(&l, Some(&a)).unwrap();
        let (standing, _) = s.standing(&l, &a, false).unwrap();
        assert_eq!(
            (standing.fn_seq, &standing.fn_recorded),
            (hw.fn_seq, &hw.fn_recorded),
            "standing and high_water as of {a}"
        );
        out.push((a, hw.fn_seq, hw.fn_recorded));
    }
    out
}

/// The highest order number of the function's versions recorded at or before each time, by the versions themselves.
fn marks_are_the_versions(s: &TStore, h: &str, ids: &[&str], what: &str) {
    let versions: Vec<(String, i64)> = ids
        .iter()
        .flat_map(|id| s.versions(&row(h, id).id(), FIRST, END).unwrap())
        .map(|v| (v.recorded, v.seq))
        .collect();
    for (a, seq, _) in marks(s, h) {
        let want = versions.iter().filter(|(r, _)| a == "now" || *r <= a).map(|(_, q)| *q).max().unwrap_or(0);
        assert_eq!(seq, want, "{what}: as of {a}");
    }
}

/// Function (of two), row, day: in order, before every other, between two, at the instant of another, a second version.
const WRITES: [(usize, &str, u32); 9] = [
    (0, "a", 5),
    (1, "a", 6),
    (0, "b", 10),
    (0, "c", 7),
    (1, "b", 3),
    (0, "d", 10),
    (0, "a", 12),
    (0, "e", 2),
    (0, "f", 20),
];

/// After a version put by plain SQL the marks are those the store's own `put_version` leaves in a second database.
fn a_version_by_plain_sql_marks_its_function(b: Backend) {
    for least_first in [false, true] {
        let (own_db, sql_db) = (TestDb::migrated(b), TestDb::migrated(b));
        let (own, sql) = (slice_store(&own_db), slice_store(&sql_db));
        let two =
            |s: &TStore| [dates(s), s.put_descriptor(&stored_descriptor(&[("id", Type::String)], "two")).unwrap()];
        let fns = two(&own);
        assert_eq!(two(&sql), fns);
        for (i, (f, id, d)) in WRITES.into_iter().enumerate() {
            let c = row(&fns[f], id);
            let bytes = signed(&c, Some(&n("1")), &day(d), &day(d));
            let r = own.put_receipt(&bytes).unwrap();
            own.put_version(&c.id(), &day(d), &r).unwrap();
            assert_eq!(sql.put_receipt(&bytes).unwrap(), r);
            // Either the least a statement can name, or what the older store named.
            if (i % 2 == 0) == least_first {
                sql_db.raw_version(&c.id(), &day(d), &r).unwrap();
            } else {
                old_statement(&sql_db, &c, &day(d), &r).unwrap();
            }
            let what = format!("write {i}, the least named first: {least_first}");
            for h in &fns {
                assert_eq!(marks(&sql, h), marks(&own, h), "{what}");
                marks_are_the_versions(&sql, h, &["a", "b", "c", "d", "e", "f"], &what);
            }
        }
    }
}

/// A store whose marks an older program left missing or too low: the migration fills them.
fn missing_and_low_marks_are_filled_by_the_migration(b: Backend) {
    let old = if b == Backend::Pg { OLD.0 } else { OLD.1 };
    // What is done to right marks: nothing, all gone, one gone in the middle, the last gone, one too low, all too low.
    let harm = [
        "",
        "DELETE FROM function_marks",
        "DELETE FROM function_marks WHERE recorded = '2026-02-07T00:00:00.000000Z'",
        "DELETE FROM function_marks WHERE recorded = '2026-02-20T00:00:00.000000Z'",
        "UPDATE function_marks SET seq_upto = 1 WHERE recorded = '2026-02-10T00:00:00.000000Z'",
        "UPDATE function_marks SET seq_upto = 1",
    ];
    for sql in harm {
        let (own_db, db) = (TestDb::migrated(b), TestDb::empty(b));
        migrate_to(&db, b, old);
        let (own, s) = (slice_store(&own_db), slice_store(&db));
        let h = dates(&own);
        assert_eq!(dates(&s), h);
        let ids = ["a", "b", "c", "d", "e", "f"];
        for (_, id, d) in WRITES.into_iter().filter(|w| w.0 == 0) {
            let c = row(&h, id);
            let bytes = signed(&c, Some(&n("1")), &day(d), &day(d));
            let r = own.put_receipt(&bytes).unwrap();
            own.put_version(&c.id(), &day(d), &r).unwrap();
            s.put_receipt(&bytes).unwrap();
            old_statement(&db, &c, &day(d), &r).unwrap();
        }
        // The marks as they should be, whoever wrote them, and then the harm.
        db.exec("DELETE FROM function_marks").unwrap();
        db.exec(
            "INSERT INTO function_marks (fn_hash, recorded, seq_upto)
             SELECT fn_hash, recorded, max(s) OVER (PARTITION BY fn_hash ORDER BY recorded ROWS UNBOUNDED PRECEDING)
               FROM (SELECT c.fn_hash, v.recorded, max(v.seq) AS s
                       FROM versions v JOIN cells c ON c.cell_id = v.cell_id
                      GROUP BY c.fn_hash, v.recorded) g",
        )
        .unwrap();
        assert_eq!(db.count("function_marks"), 6, "setup: six instants");
        if !sql.is_empty() {
            db.exec(sql).unwrap();
        }
        drop(s);
        assert_eq!(apply_rest(&db, b).first(), Some(&(old as u32 + 1)));
        let s = db.store();
        assert_eq!(marks(&s, &h), marks(&own, &h), "after {sql:?}");
        marks_are_the_versions(&s, &h, &ids, sql);
        // And a version written between two others afterwards raises the later ones.
        let c = row(&h, "z");
        let r = s.put_receipt(&signed(&c, Some(&n("1")), &day(8), &day(8))).unwrap();
        old_statement(&db, &c, &day(8), &r).unwrap();
        marks_are_the_versions(&s, &h, &["a", "b", "c", "d", "e", "f", "z"], "written after the migration");
    }
}

// ---- slice_withdrawn_latest, mended --------------------------------------------------------------------------------

/// Contract case 16: the latest tx and the latest asof, each by itself. Before, both were those of the withdrawal with the
/// latest tx, so that with one signed ahead and a later plain one the asof was too early.
fn the_latest_withdrawal_tx_and_asof_each_by_itself(b: Backend) {
    let db = TestDb::migrated(b);
    let s = slice_store(&db);
    let h = dates(&s);
    let mut hist = Hist::default();
    for id in ["a", "b", "c"] {
        hist.put(&s, &row(&h, id), Some(n("1")), &day(1), &day(1));
    }
    hist.put(&s, &row(&h, "a"), None, &day(3), &day(6));
    hist.put(&s, &row(&h, "b"), None, &day(4), &day(4));
    let whole = every_row(&h);
    let at = |d: u32| s.slice_withdrawn_latest(&whole, &day(d)).unwrap();
    assert_eq!(at(3), None, "a's does not answer yet");
    assert_eq!(at(4), Some((day(4), day(4))), "b's alone");
    assert_eq!(at(5), Some((day(4), day(4))));
    assert_eq!(at(6), Some((day(4), day(6))), "the tx of b's, the asof of a's");
    // The other order: the later tx also has the later asof.
    hist.put(&s, &row(&h, "c"), None, &day(7), &day(8));
    assert_eq!(at(7), Some((day(4), day(6))));
    assert_eq!(at(8), Some((day(7), day(8))));
    // A row that is back does not count any more; the others still do.
    hist.put(&s, &row(&h, "c"), Some(n("1")), &day(9), &day(9));
    assert_eq!(at(9), Some((day(4), day(6))));
    // A row that left the value and was then withdrawn: withdrawn from the list, long gone from the value.
    hist.put(&s, &row(&h, "d"), Some(n("1")), &day(10), &day(10));
    hist.put(&s, &row(&h, "d"), Some(n("2")), &day(11), &day(11));
    hist.put(&s, &row(&h, "d"), None, &day(12), &day(12));
    assert_eq!(at(12), Some((day(12), day(12))));
    assert_eq!(s.slice_departed_latest(&by_value(&whole, &n("1")), &day(12)).unwrap(), Some((day(11), day(11))));
    for d in 1..=12 {
        for v in ["1", "2"] {
            check(&s, &hist, &whole, &all, &n(v), &day(d), "withdrawn");
        }
    }
}

// ---- a random history ----------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn inst(minutes: usize) -> String {
    format!("2026-03-{:02}T{:02}:{:02}:00.000000Z", 1 + minutes / 1440, (minutes / 60) % 24, minutes % 60)
}

/// Whether a cell is of the slice.
type Inside = Box<dyn Fn(&Cell) -> bool>;

/// Rows with two keys moved about at random, signed ahead, withdrawn, recorded again, recorded later than signed, put by the
/// store and by plain SQL; every read is compared with the history. WHERE_SEED sets another seed.
fn a_random_history(b: Backend) {
    let seed: u64 = std::env::var("WHERE_SEED").ok().and_then(|x| x.parse().ok()).unwrap_or(41);
    for world in 0..2u64 {
        let mut r = Rng((seed + world).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let db = TestDb::migrated(b);
        let clock = Clock::at(&inst(0));
        let s = rec_store(&db, &clock);
        let h = lines(&s);
        let any = r#""*""#;
        let slices: [(Slice, Inside); 3] = [
            (line_slice(&h, any, any, any), Box::new(all)),
            (
                line_slice(&h, r#"{"type":"string","value":"x"}"#, any, any),
                Box::new(|c: &Cell| c.args["book"].scalar().unwrap() == &text("x")),
            ),
            (
                line_slice(&h, any, any, r#"{"hi":"10","lo":"2","type":"number"}"#),
                Box::new(|c: &Cell| c.args["no"].scalar().unwrap() != &n("1")),
            ),
        ];
        let values = [n("1"), n("2"), n("3"), text("1")];
        let mut hist = Hist::default();
        let (mut departures, mut ahead, mut apart) = (0, 0, 0);
        for step in 1..=90usize {
            let now = step * 10;
            let c = line(&h, ["x", "y"][r.below(2)], ["d1", "d2"][r.below(2)], ["1", "2", "10"][r.below(3)]);
            let v = match r.below(12) {
                0 | 1 => None,
                2 => Some(text("1")),
                k => Some(n(&(1 + k % 3).to_string())),
            };
            let (tx, asof) = (inst(now), inst(now + [0, 0, 0, 25, 60][r.below(5)]));
            ahead += usize::from(asof > tx);
            // The store's clock is sometimes ahead of the signature: recorded later than signed.
            let late = [0, 0, 7][r.below(3)];
            clock.set(&inst(now + late));
            if late == 0 && r.below(4) == 0 {
                let receipt = s.put_receipt(&signed(&c, v.as_ref(), &tx, &asof)).unwrap();
                old_statement(&db, &c, &tx, &receipt).unwrap();
                hist.note(&s, &c, v, &receipt);
            } else {
                hist.put(&s, &c, v, &tx, &asof);
            }
            apart += usize::from(late > 0);
            if step % 6 != 0 {
                continue;
            }
            for a in [inst(now), inst(now + 10), inst(1 + r.below(now)), inst(1 + r.below(now + 60)), END.to_string()] {
                for (sl, inside) in &slices {
                    for v in &values {
                        let what = format!("seed {seed}, world {world}, step {step}");
                        check(&s, &hist, sl, inside.as_ref(), v, &a, &what);
                        departures += usize::from(hist.departed(inside.as_ref(), v, &a).is_some());
                    }
                }
                let (whole, inside) = &slices[0];
                let docs = [vec![vec![text("d1")]], vec![vec![text("d1")], vec![text("d2")]]];
                for keys in &docs {
                    check_at(&s, &hist, whole, inside.as_ref(), &["doc"], keys, &a);
                    check_at(&s, &hist, &slices[1].0, slices[1].1.as_ref(), &["doc"], keys, &a);
                }
                let pairs = [vec![text("d1"), n("10")], vec![text("d2"), n("1")]];
                check_at(&s, &hist, whole, inside.as_ref(), &["doc", "no"], &pairs, &a);
            }
        }
        for (c, vs) in hist.cells.values() {
            let want: BTreeSet<Scalar> = vs.iter().filter_map(|v| v.v.clone()).collect();
            let got: BTreeSet<Scalar> = s.cell_values(&c.id()).unwrap().into_iter().collect();
            assert_eq!(got, want, "cell_values");
        }
        assert!(departures > 50 && ahead > 10 && apart > 10, "blunt: {departures} {ahead} {apart}");
    }
}

backends!(
    the_histories_of_the_vectors,
    an_empty_store_and_a_malformed_instant,
    rows_of_another_function_name_or_namespace_are_none,
    the_type_counts_and_a_blob_and_a_withdrawal_are_no_value,
    the_values_a_cell_ever_had,
    the_seq_moves_with_the_rows_and_stays_for_a_move_elsewhere,
    no_method_reads_a_value_slice_as_its_whole_list,
    its_definition_and_manifest_are_its_own,
    at_the_keys_of_some_of_several_open_arguments,
    many_keys,
    a_departure_has_the_time_it_was_recorded,
    a_version_written_by_an_older_program_is_found,
    a_visit_recorded_late,
    a_store_that_holds_versions_is_migrated,
    a_version_by_plain_sql_marks_its_function,
    missing_and_low_marks_are_filled_by_the_migration,
    the_latest_withdrawal_tx_and_asof_each_by_itself,
    a_random_history,
);
