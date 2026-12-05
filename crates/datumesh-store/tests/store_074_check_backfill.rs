//! Store 0.7.4, the freshness walk, found on the rehearsal of production's copy (5 Dec, gap 2): a computed version
//! made before migration 21 has no check row, and nothing ever makes one, so the engine walks it at every restart
//! (about 13,270 statements and 2-2.7 s for production's `bank_rate_change`, each time). The coordinator's ruling: a
//! recheck that finds an existing version still valid, and finds it has no check row, writes one, once, with
//! `ON CONFLICT DO NOTHING` (the contract's "upserted by a recheck"; a write caused by a read, accepted as the checked
//! columns' upsert is). Its lineage is built as at a computation; born and checked are the counter at the recheck's
//! start and its as-of instant.
//!
//! `record_checked` cannot do it (it "writes no row, only moves the check of a row that exists", pinned in
//! store_074_freshness_walk.rs), nor `put_computed_checked` (it writes the version too, and another call for an
//! existing version is that version's second writer). So the store gains one method. API under test (NEW, not in src
//! when these tests were written; the contract note is in HANDOVER-freshness-walk-impl.md):
//!
//! ```text
//! /// Writes the lineage check of the existing computed version (`cell_id`, `tx`, `asof`) whose receipt is
//! /// `receipt_hash`, when it has none (a version made before migration 21, or by `put_computed`, found fresh by a
//! /// recheck): born and checked values both `born`. One statement, `INSERT ... ON CONFLICT DO NOTHING`: a check
//! /// that exists is left as it is. Writes nothing when no such version exists. Arguments as put_computed_checked
//! /// checks them (Error::Invalid). Since 0.7.4; the default is Error::Unsupported.
//! fn put_check_if_absent(&self, cell_id: &str, tx: &str, asof: &str, receipt_hash: &str,
//!                        lineage: &Lineage, born: (i64, &str)) -> Result<()>;
//! ```
//!
//! Every test runs on both backends (the contract, section 4: PostgreSQL and SQLite alike).

#[macro_use]
mod common;

use common::*;
use datumesh_core::Receipt;
use datumesh_store::{CheckRow, Error, Lineage, Version};

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

/// A store with one computed version (tx = asof = day 2) made by `put_computed`, so with no check, as a version made
/// before migration 21 is.
struct Old {
    db: TestDb,
    s: TStore,
    input: String,
    cell: String,
    rh: String,
}

impl Old {
    fn new(b: Backend) -> Old {
        let db = TestDb::migrated(b);
        let s = db.store();
        put_vector_keys(&s, &vector("receipt/stored-number"));
        let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
        let bytes = lineage_with(&[&input], "110", &day(2), &day(2));
        let cell = Receipt::from_json(&bytes).unwrap().cell().id();
        let rh = s.put_receipt(&bytes).unwrap();
        s.put_computed(&cell, &day(2), &rh).unwrap();
        Old { db, s, input, cell, rh }
    }

    fn held(&self, asof: &str) -> Option<(Version, Option<CheckRow>)> {
        self.s.held_check(&self.cell, asof).unwrap_or_else(|e| panic!("held_check: {e:?}"))
    }

    /// The check of the day-2 version, if any.
    fn check(&self) -> Option<CheckRow> {
        let (v, c) = self.held(&day(2)).expect("the day-2 version");
        assert_eq!((v.tx.as_str(), v.receipt_hash.as_str()), (day(2).as_str(), self.rh.as_str()));
        c
    }

    fn versions(&self) -> Vec<Vec<String>> {
        self.db.texts(
            "SELECT cell_id || '|' || tx || '|' || asof || '|' || receipt_hash FROM computed_versions ORDER BY 1",
        )
    }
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

const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const G: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// A version with no check gains one: the lineage as given, born and checked both the given values; the version itself
/// is not touched; `held_check` then gives it. FAILS until the method exists.
fn a_version_without_a_check_gains_one(b: Backend) {
    let o = Old::new(b);
    assert_eq!(o.check(), None, "put_computed: no check");
    let versions = o.versions();
    let l = lineage(&[F], &["CC-BY-4.0", "OGL-UK-3.0"]);
    o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &l, (7, &day(3)))
        .unwrap_or_else(|e| panic!("put_check_if_absent: {e:?}"));
    let c = o.check().expect("the version has its check now");
    assert_eq!(c.lineage, l, "the lineage as given");
    assert_eq!((c.born_seq, c.born_recorded.as_str()), (7, day(3).as_str()), "born");
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (7, day(3).as_str()), "checked starts at born");
    assert_eq!(o.db.count("computed_checks"), 1);
    assert_eq!(o.versions(), versions, "the version is not touched");
    // From then on a recheck moves it as any other check.
    o.s.record_checked(&o.cell, &day(2), &day(2), 9, &day(4)).unwrap();
    let c = o.check().unwrap();
    assert_eq!((c.born_seq, c.checked_seq, c.checked_recorded.as_str()), (7, 9, day(4).as_str()));
}

/// Once only: a check that exists (written by the computation, or by an earlier call, and moved since) is left as it
/// is, whatever lineage and numbers a later call brings: `ON CONFLICT DO NOTHING`, never back, never replaced.
fn a_check_that_exists_is_left_as_it_is(b: Backend) {
    let o = Old::new(b);
    let first = lineage(&[F], &["CC-BY-4.0"]);
    o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &first, (5, &day(2)))
        .unwrap_or_else(|e| panic!("put_check_if_absent: {e:?}"));
    o.s.record_checked(&o.cell, &day(2), &day(2), 9, &day(4)).unwrap();
    let before = o.check().unwrap();
    // a second recheck that found no row when it began (two readers at once)
    o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &lineage(&[F, G], &["CC0-1.0"]), (3, &day(3)))
        .unwrap_or_else(|e| panic!("a second call is not an error: {e:?}"));
    o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &first, (20, &day(6))).unwrap();
    assert_eq!(o.check().unwrap(), before, "the check is as it was");
    assert_eq!(o.db.count("computed_checks"), 1);
    // A version written with its check by the computation: the same.
    let bytes = lineage_with(&[&o.input], "111", &day(3), &day(3));
    let r3 = o.s.put_receipt(&bytes).unwrap();
    o.s.put_computed_checked(&o.cell, &day(3), &r3, &first, (11, &day(3))).unwrap();
    let born = o.held(&day(3)).unwrap().1.unwrap();
    o.s.put_check_if_absent(&o.cell, &day(3), &day(3), &r3, &lineage(&[G], &[]), (2, &day(5))).unwrap();
    assert_eq!(o.held(&day(3)).unwrap().1.unwrap(), born);
    assert_eq!(o.db.count("computed_checks"), 2);
}

/// No row without the version: a key with no computed version, or the key of a version whose receipt is another,
/// writes nothing (a check row is only ever the check of a computed version, one per version).
fn no_row_without_the_version(b: Backend) {
    let o = Old::new(b);
    let l = lineage(&[F], &["CC-BY-4.0"]);
    // the method exists and works (else the rest passes for the wrong reason)
    o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &l, (5, &day(2)))
        .unwrap_or_else(|e| panic!("put_check_if_absent: {e:?}"));
    assert_eq!(o.db.count("computed_checks"), 1);
    // no version at day 3
    match o.s.put_check_if_absent(&o.cell, &day(3), &day(3), &o.rh, &l, (6, &day(3))) {
        Ok(()) | Err(Error::NotFound { .. }) => {}
        other => panic!("no version at the key: nothing written, Ok or NotFound, not {other:?}"),
    }
    // another receipt at the key of a version that has no check
    let bytes = lineage_with(&[&o.input], "112", &day(4), &day(4));
    let r4 = o.s.put_receipt(&bytes).unwrap();
    o.s.put_computed(&o.cell, &day(4), &r4).unwrap();
    let other = o.s.put_receipt(&lineage_with(&[&o.input], "999", &day(4), &day(4))).unwrap();
    match o.s.put_check_if_absent(&o.cell, &day(4), &day(4), &other, &l, (7, &day(4))) {
        Ok(()) | Err(Error::NotFound { .. }) | Err(Error::Conflict { .. }) => {}
        other => panic!("another receipt at the key: nothing written, not {other:?}"),
    }
    assert_eq!(o.db.count("computed_checks"), 1, "no row for a key without that version");
    assert_eq!(o.held(&day(4)).unwrap().1, None);
}

/// Bad arguments are refused as `put_computed_checked` refuses them, and write nothing.
fn bad_arguments_write_nothing(b: Backend) {
    let o = Old::new(b);
    let l = lineage(&[F], &["CC-BY-4.0"]);
    let mut odd = l.clone();
    odd.name_fns.push(G.to_string());
    for (what, r) in [
        (
            "names and name_fns of unequal length",
            o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &odd, (1, &day(2))),
        ),
        ("a bad cell id", o.s.put_check_if_absent("not-a-cell", &day(2), &day(2), &o.rh, &l, (1, &day(2)))),
        ("a bad recorded instant", o.s.put_check_if_absent(&o.cell, &day(2), &day(2), &o.rh, &l, (1, "yesterday"))),
    ] {
        assert!(matches!(r, Err(Error::Invalid(_))), "{what}: Invalid, not {r:?}");
    }
    assert_eq!(o.db.count("computed_checks"), 0);
    assert_eq!(o.check(), None);
}

backends!(
    a_version_without_a_check_gains_one,
    a_check_that_exists_is_left_as_it_is,
    no_row_without_the_version,
    bad_arguments_write_nothing,
);
