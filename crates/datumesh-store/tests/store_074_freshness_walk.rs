//! Store 0.7.4, the freshness walk (CONTRACT-freshness-walk.md sections 2 and 4, ruling 17 of 5 Dec): each computed
//! version carries its lineage summary and the order number it was last found fresh at, so that a held read is a
//! comparison with the high-water of the stored functions, names and hosts it read, not a walk. No triggers.
//!
//! API under test (the implementer's, store 0.7.4 working tree; `held_check` in the contract's form, decided by the
//! test writer on 5 Dec):
//!
//! ```text
//! pub struct Lineage { pub fns, pub names, pub name_fns, pub hosts, pub input_licences: Vec<String> }
//! pub struct CheckRow { pub lineage: Lineage, pub born_seq: i64, pub born_recorded: String,
//!                       pub checked_seq: i64, pub checked_recorded: String }
//! pub struct HighWater { pub fn_seq: i64, pub fn_recorded: String, pub name_tx: String, pub host_at: String }
//! fn put_computed_checked(&self, cell_id, tx, receipt_hash, &Lineage, born: (i64, &str)) -> Result<()>;
//! fn held_check(&self, cell_id, asof) -> Result<Option<(Version, Option<CheckRow>)>>;
//!     // the contract's form (section 4): the computed version answering as of `asof` (computed_asof's rule) and
//!     // its check, in ONE statement, so that a held read is two statements (this, then high_water); None when the
//!     // cell has no computed version as of `asof`; the check None when the version has none (judged by the walk)
//! fn high_water(&self, &Lineage, asof: Option<&str>) -> Result<HighWater>;
//! fn record_checked(&self, cell_id, tx, asof, checked_seq, checked_recorded) -> Result<()>;
//! fn seq_horizon(&self) -> Result<i64>;
//! ```
//!
//! Names have no order number yet: a binding's high-water is the instant it was recorded at, the store's rule for
//! versions (`max(signed tx, the store's recording clock)`, the signed tx with no clock). "Written after the check"
//! means written with the clock after it.
//!
//! How the tests read a verdict (section 2, "a held read"): a held version is fresh when every high-water of its
//! lineage is at or below its check, that is `fn_seq <= checked_seq`, and the names' and hosts' times (they have
//! no order number yet) at or below `checked_recorded`. That reading is [`moved`]; the store gives the numbers, the
//! engine compares them.
//!
//! What is pinned:
//! * the migration (PostgreSQL 21; SQLite its next) adds the one table and **no trigger and no foreign key**,
//!   changes no existing row, and its header names it as the one table that is not append-only;
//! * a check row round-trips, born values and checked values, one row per computed version, beside the version;
//! * the high-water per function as of now and as of a past recorded time, and what moves it: a correction, a
//!   withdrawal, a backfill (signed earlier, recorded later), a new slice member, a rebinding, a writer in another
//!   connection; and what does not: an unrelated write, a computed version;
//! * a past high-water before and after a write;
//! * `record_checked` moves the check forward only, never back, and never makes a row;
//! * a read writes nothing; the storage per held version is one row, updated in place;
//! * `seq_horizon` stays below a version still being written;
//! * SQLite: the contract (section 4, "PostgreSQL and SQLite alike") requires it, so every test runs on both backends
//!   and fails on SQLite while it answers `Unsupported`;
//! * PostgreSQL: the store's reads of a held check and of a high-water, current or past, read a number of rows that
//!   does not grow with the function's cells (the standing rule the contract quotes: a public request causes no
//!   work that grows with the data).

#[macro_use]
mod common;

use std::sync::{Arc, Mutex};

use common::*;
use datumesh_core::{Receipt, Type, Withdrawal};
use datumesh_store::{
    migrate, CellWrite, CheckRow, Error, HighWater, Lineage, PoolOptions, SqliteOptions, SqliteStore, Version,
};

const FIRST: &str = "0001-01-01T00:00:00.000000Z";
const END: &str = "9999-12-31T23:59:59.999999Z";

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

/// A clock the test sets (the store records a version at max(signed tx, clock)).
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

/// A store of `db` recording at `clock`, with the vectors' key documents and SLICE_HOST's.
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
    put_vector_keys(&s, &vector("receipt/stored-number"));
    s.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
    s
}

fn function(s: &TStore, body: &str) -> String {
    s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], body)).unwrap()
}

fn kcell(h: &str, k: u32) -> datumesh_core::Cell {
    slice_cell("f", h, &[("k", sc(Type::Number, &k.to_string()))])
}

const NAME_F: &str = "slices.example.org/f";
const NAME_G: &str = "slices.example.org/g";

fn lineage_of(fns: &[&str], names: &[(&str, &str)]) -> Lineage {
    Lineage {
        fns: fns.iter().map(|s| s.to_string()).collect(),
        names: names.iter().map(|(n, _)| n.to_string()).collect(),
        name_fns: names.iter().map(|(_, h)| h.to_string()).collect(),
        hosts: vec![SLICE_HOST.to_string()],
        input_licences: vec!["CC0-1.0".to_string()],
    }
}

/// The verdict as the tests read section 2: something of the lineage was written after the check.
fn moved(c: &CheckRow, hw: &HighWater) -> bool {
    hw.fn_seq > c.checked_seq
        || hw.name_tx.as_str() > c.checked_recorded.as_str()
        || hw.host_at.as_str() > c.checked_recorded.as_str()
}

/// `held_check`, unwrapped: the version answering as of `asof` and its check.
fn held(s: &TStore, cell: &str, asof: &str) -> Option<(Version, Option<CheckRow>)> {
    s.held_check(cell, asof).unwrap_or_else(|e| panic!("held_check: {e:?}"))
}

/// The highest order number of any version in the store (0 when none): the counter a computation starts at in
/// these tests (independent of `seq_horizon`, which has tests of its own).
fn max_seq(db: &TestDb) -> i64 {
    db.int("SELECT coalesce(max(seq), 0) FROM versions")
}

/// The world most tests share: stored function `f` with two members recorded at day 1, an unrelated stored function
/// `g` with one, the name NAME_F bound to `f` at day 1, and one computed version (the computed-with-lineage cell,
/// at day 2) whose lineage is `{f}` and NAME_F, checked at its birth: (max seq, day 2).
struct World {
    db: TestDb,
    s: TStore,
    clock: Clock,
    f: String,
    g: String,
    /// The stored-number receipt the computed receipts read.
    input: String,
    /// The computed cell.
    cell: String,
    /// The computed version's receipt (tx = asof = day 2).
    rh: String,
    lineage: Lineage,
    born_seq: i64,
}

impl World {
    fn new(b: Backend) -> World {
        let db = TestDb::migrated(b);
        let clock = Clock::at(FIRST);
        let s = rec_store(&db, &clock);
        let f = function(&s, "f");
        let g = function(&s, "g");
        put_member(&s, &kcell(&f, 1), "1", &day(1), &day(1));
        put_member(&s, &kcell(&f, 2), "2", &day(1), &day(1));
        put_member(&s, &kcell(&g, 1), "9", &day(1), &day(1));
        s.bind_name(NAME_F, &f, &day(1)).unwrap();
        s.bind_name(NAME_G, &g, &day(1)).unwrap();
        let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
        let bytes = lineage_with(&[&input], "110", &day(2), &day(2));
        let cell = Receipt::from_json(&bytes).unwrap().cell().id();
        let rh = s.put_receipt(&bytes).unwrap();
        let lineage = lineage_of(&[&f], &[(NAME_F, &f)]);
        let born_seq = max_seq(&db);
        s.put_computed_checked(&cell, &day(2), &rh, &lineage, (born_seq, &day(2)))
            .unwrap_or_else(|e| panic!("put_computed_checked: {e:?}"));
        World { db, s, clock, f, g, input, cell, rh, lineage, born_seq }
    }

    /// The check of the day-2 version (the one answering as of day 2).
    fn check(&self) -> CheckRow {
        let (v, c) = held(&self.s, &self.cell, &day(2)).expect("a version as of day 2");
        assert_eq!((v.tx.as_str(), v.receipt_hash.as_str()), (day(2).as_str(), self.rh.as_str()));
        c.expect("the computed version has its check")
    }

    fn hw(&self, asof: Option<&str>) -> HighWater {
        self.s.high_water(&self.lineage, asof).unwrap_or_else(|e| panic!("high_water: {e:?}"))
    }

    fn moved_now(&self) -> bool {
        moved(&self.check(), &self.hw(None))
    }

    /// Another computed version of the same cell at `tx` (tx = asof), with its receipt; returns the receipt hash.
    fn computed_receipt(&self, value: &str, tx: &str) -> String {
        self.s.put_receipt(&lineage_with(&[&self.input], value, tx, tx)).unwrap()
    }
}

// ---- the migration ---------------------------------------------------------------------------------------------

fn migrations_of(b: Backend) -> &'static [migrate::Migration] {
    match b {
        Backend::Pg => migrate::MIGRATIONS,
        Backend::Sqlite => migrate::sqlite::MIGRATIONS,
    }
}

/// The migration that makes `computed_checks`, and its index in the list.
fn the_migration(b: Backend) -> (usize, &'static migrate::Migration) {
    migrations_of(b)
        .iter()
        .enumerate()
        .find(|(_, m)| m.sql.to_lowercase().contains("create table computed_checks"))
        .unwrap_or_else(|| {
            panic!("{b:?}: no migration creates computed_checks (the contract: PostgreSQL and SQLite alike)")
        })
}

/// The statements of a migration, comments removed, lower case.
fn code_of(sql: &str) -> String {
    sql.lines().map(|l| l.split("--").next().unwrap()).collect::<Vec<_>>().join("\n").to_lowercase()
}

/// The migration is number 21 on PostgreSQL and 17 on SQLite (its number, not its place in the list), adds the one
/// table, and its statements hold no trigger, no foreign key and no change to an existing table; its header names
/// `computed_checks` as the one table that is not append-only.
fn the_migration_is_21_or_17_and_adds_no_trigger_and_no_foreign_key(b: Backend) {
    let (i, m) = the_migration(b);
    let number = match b {
        Backend::Pg => 21,
        Backend::Sqlite => 17,
    };
    assert_eq!(i + 1, number, "{}: the freshness migration is number {number}", m.name);
    assert_eq!(m.version as usize, number);
    let code = code_of(m.sql);
    for bad in ["trigger", "references", "foreign key", "drop ", "delete ", "update ", "alter table", "rule "] {
        assert!(!code.contains(bad), "{}: `{bad}` in its statements", m.name);
    }
    let header: String = m
        .sql
        .lines()
        .filter(|l| l.trim_start().starts_with("--"))
        .map(|l| l.trim_start().trim_start_matches('-').trim())
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    assert!(header.contains("not append-only"), "{}: the header names the one table that is not append-only", m.name);
}

/// The triggers and foreign keys of a database (PostgreSQL: user triggers and FK constraints; SQLite: trigger rows
/// and every table's foreign key list), as sorted texts.
fn triggers_and_fks(db: &TestDb) -> (Vec<String>, Vec<String>) {
    let flat = |v: Vec<Vec<String>>| v.into_iter().map(|r| r.join("|")).collect::<Vec<_>>();
    match db.backend {
        Backend::Pg => (
            flat(db.texts(
                "SELECT tgrelid::regclass::text || '.' || tgname FROM pg_trigger WHERE NOT tgisinternal ORDER BY 1",
            )),
            flat(db.texts(
                "SELECT conrelid::regclass::text || '->' || confrelid::regclass::text FROM pg_constraint \
                  WHERE contype = 'f' ORDER BY 1",
            )),
        ),
        Backend::Sqlite => (
            flat(db.texts("SELECT tbl_name || '.' || name FROM sqlite_master WHERE type = 'trigger' ORDER BY 1")),
            flat(db.texts(
                "SELECT m.name || '->' || f.\"table\" FROM sqlite_master m, pragma_foreign_key_list(m.name) f \
                  WHERE m.type = 'table' ORDER BY 1",
            )),
        ),
    }
}

/// Applies migrations `ms` to an empty database by hand (as `the_migration_applies_on_a_store_with_rows` of 0.7.3
/// does), recording each.
fn apply_by_hand(db: &TestDb, ms: &[migrate::Migration]) {
    db.exec(db.pick(
        "CREATE TABLE IF NOT EXISTS datumesh_schema_migrations (version integer PRIMARY KEY, name text NOT NULL, checksum text NOT NULL, applied_at timestamptz NOT NULL DEFAULT now())",
        "CREATE TABLE IF NOT EXISTS datumesh_schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, checksum TEXT NOT NULL, applied_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))) STRICT",
    ))
    .unwrap();
    for m in ms {
        db.exec(m.sql).unwrap_or_else(|e| panic!("{}: {e}", m.name));
        db.exec(&format!(
            "INSERT INTO datumesh_schema_migrations (version, name, checksum) VALUES ({}, '{}', '{}')",
            m.version,
            m.name,
            m.checksum()
        ))
        .unwrap();
    }
}

/// In the database: the new table has no trigger and no foreign key (to or from it), and the migration adds no
/// trigger or foreign key anywhere (the lists before and after it are equal).
fn the_migrated_database_has_no_new_trigger_and_no_foreign_key(b: Backend) {
    let (i, _) = the_migration(b);
    let before = TestDb::empty(b);
    apply_by_hand(&before, &migrations_of(b)[..i]);
    let after = TestDb::empty(b);
    apply_by_hand(&after, &migrations_of(b)[..=i]);
    let (tb, fb) = triggers_and_fks(&before);
    let (ta, fa) = triggers_and_fks(&after);
    assert!(ta.iter().all(|t| !t.starts_with("computed_checks.")), "a trigger on computed_checks: {ta:?}");
    assert!(fa.iter().all(|f| !f.contains("computed_checks")), "a foreign key of computed_checks: {fa:?}");
    assert_eq!(ta, tb, "the migration adds no trigger");
    assert_eq!(fa, fb, "the migration adds no foreign key");
    assert_eq!(after.count("computed_checks"), 0);
}

/// On a store migrated to the migration before, with rows (a stored version and a computed version), the migration
/// applies alone and changes no stored row; the old computed version has no check (it is judged by the walk), and no
/// read makes one for it.
fn the_migration_applies_on_a_store_with_rows_and_old_versions_have_no_check(b: Backend) {
    let (i, m) = the_migration(b);
    let db = TestDb::empty(b);
    apply_by_hand(&db, &migrations_of(b)[..i]);
    let s = db.store();
    let h1 = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
    let usd = Receipt::from_json(&stored_number_at("1.1", &day(1))).unwrap().cell().id();
    s.put_version(&usd, &day(1), &h1).unwrap();
    let bytes = lineage_with(&[&h1], "110", &day(2), &day(2));
    let cell = Receipt::from_json(&bytes).unwrap().cell().id();
    let rh = s.put_receipt(&bytes).unwrap();
    s.put_computed(&cell, &day(2), &rh).unwrap();
    let rows = |db: &TestDb| {
        (
            db.texts("SELECT cell_id || '|' || tx || '|' || receipt_hash || '|' || recorded FROM versions ORDER BY 1"),
            db.texts(
                "SELECT cell_id || '|' || tx || '|' || asof || '|' || receipt_hash FROM computed_versions ORDER BY 1",
            ),
            db.count("receipts"),
            db.count("cells"),
        )
    };
    let before = rows(&db);
    drop(s);
    db.exec(m.sql).unwrap_or_else(|e| panic!("{}: {e}", m.name));
    assert_eq!(rows(&db), before, "{}: no stored row changes", m.name);
    // The checks on this migration alone stay, before the later ones are applied: it adds no check row for the old version.
    assert_eq!(db.count("computed_checks"), 0, "{}: no check row exists for the old version", m.name);
    // Changed on 25 Dec 2026 (planner's note 25-18): the current program needs the newest migration before it reads (later
    // migrations add columns the store reads), so the later migrations are applied by hand here, and then the read below is
    // made as before.
    apply_by_hand(&db, &migrations_of(b)[i + 1..]);
    assert_eq!(rows(&db), before, "the later migrations change no stored row either");
    let s = db.store();
    let (v, c) = held(&s, &cell, &day(2)).expect("the old version answers as of day 2");
    assert_eq!((v.tx.as_str(), v.receipt_hash.as_str()), (day(2).as_str(), rh.as_str()));
    assert_eq!(c, None, "a version made before the migration: no check");
    assert_eq!(db.count("computed_checks"), 0, "a read makes no check row");
}

// ---- a check row -----------------------------------------------------------------------------------------------

/// `put_computed_checked` writes the version and its check; `held_check` gives the lineage as written and the born
/// values, with the check starting at them.
fn a_check_row_round_trips_with_born_and_checked_values(b: Backend) {
    let w = World::new(b);
    let c = w.check();
    assert_eq!(c.lineage, w.lineage, "the lineage as written");
    assert_eq!((c.born_seq, c.born_recorded.as_str()), (w.born_seq, day(2).as_str()), "born");
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (w.born_seq, day(2).as_str()), "the check starts at born");
    // The version itself, as put_computed makes it.
    let v = w.s.computed_asof(&w.cell, &day(2)).unwrap().expect("the computed version is written too");
    assert_eq!((v.tx.as_str(), v.receipt_hash.as_str()), (day(2).as_str(), w.rh.as_str()));
    assert_eq!(w.db.count("computed_checks"), 1);
    // A lineage with several functions, names and hosts, and empty lists, keep their order and contents.
    let rich = Lineage {
        fns: vec![w.f.clone(), w.g.clone()],
        names: vec![NAME_F.to_string(), NAME_G.to_string()],
        name_fns: vec![w.f.clone(), w.g.clone()],
        hosts: vec!["rates.example.org".to_string(), SLICE_HOST.to_string()],
        input_licences: vec!["CC0-1.0".to_string(), "CC-BY-4.0".to_string(), "CC0-1.0".to_string()],
    };
    let r3 = w.computed_receipt("111", &day(3));
    w.s.put_computed_checked(&w.cell, &day(3), &r3, &rich, (7, &day(3))).unwrap();
    let (v3, c3) = held(&w.s, &w.cell, &day(3)).unwrap();
    assert_eq!((v3.tx.as_str(), v3.receipt_hash.as_str()), (day(3).as_str(), r3.as_str()), "the version as of day 3");
    let c3 = c3.unwrap();
    assert_eq!(c3.lineage, rich);
    assert_eq!((c3.born_seq, c3.checked_seq), (7, 7));
    let r4 = w.computed_receipt("112", &day(4));
    w.s.put_computed_checked(&w.cell, &day(4), &r4, &Lineage::default(), (8, &day(4))).unwrap();
    assert_eq!(held(&w.s, &w.cell, &day(4)).unwrap().1.unwrap().lineage, Lineage::default());
    // As of an instant between versions: the earlier one (computed_asof's rule).
    let (vb, cb) = held(&w.s, &w.cell, "2024-03-03T12:00:00.000000Z").unwrap();
    assert_eq!((vb.tx.as_str(), cb.unwrap().born_seq), (day(3).as_str(), 7));
    // One row per computed version; the first is as it was.
    assert_eq!(w.db.count("computed_checks"), 3);
    assert_eq!(w.check(), c);
    // Before the first version: nothing; a cell with no computed version: nothing.
    assert_eq!(held(&w.s, &w.cell, &day(1)), None);
    assert_eq!(held(&w.s, &kcell(&w.f, 1).id(), &day(9)), None, "a stored cell has no computed version");
    // A version made by put_computed alone: the version, no check.
    let r5 = w.computed_receipt("113", &day(5));
    w.s.put_computed(&w.cell, &day(5), &r5).unwrap();
    let (v5, c5) = held(&w.s, &w.cell, &day(9)).unwrap();
    assert_eq!((v5.tx.as_str(), c5), (day(5).as_str(), None));
}

/// Bad arguments write nothing, neither the version nor its check; another receipt at an existing key is a conflict
/// and leaves the check as it was; the same call again leaves one row.
fn put_computed_checked_refuses_and_conflicts_without_writing(b: Backend) {
    let w = World::new(b);
    let c = w.check();
    let r3 = w.computed_receipt("111", &day(3));
    let mut odd = w.lineage.clone();
    odd.name_fns.push(w.g.clone());
    assert!(matches!(w.s.put_computed_checked(&w.cell, &day(3), &r3, &odd, (1, &day(3))), Err(Error::Invalid(_))));
    assert!(matches!(
        w.s.put_computed_checked("not-a-cell", &day(3), &r3, &w.lineage, (1, &day(3))),
        Err(Error::Invalid(_))
    ));
    assert!(matches!(
        w.s.put_computed_checked(&w.cell, &day(3), &r3, &w.lineage, (1, "yesterday")),
        Err(Error::Invalid(_))
    ));
    assert_eq!(w.s.computed_asof(&w.cell, &day(3)).unwrap().unwrap().tx, day(2), "no version written");
    assert_eq!(w.db.count("computed_checks"), 1);
    // Another receipt at the existing key (cell, day 2, day 2).
    let other = w.s.put_receipt(&lineage_with(&[&w.input], "999", &day(2), &day(2))).unwrap();
    assert!(matches!(
        w.s.put_computed_checked(&w.cell, &day(2), &other, &w.lineage, (99, &day(2))),
        Err(Error::Conflict { .. })
    ));
    assert_eq!(w.check(), c, "the check is as it was");
    // The same version again (a second writer of it): one row, its check not moved back.
    w.s.record_checked(&w.cell, &day(2), &day(2), w.born_seq + 5, &day(6)).unwrap();
    w.s.put_computed_checked(&w.cell, &day(2), &w.rh, &w.lineage, (w.born_seq, &day(2))).unwrap();
    assert_eq!(w.db.count("computed_checks"), 1);
    let again = w.check();
    assert_eq!((again.checked_seq, again.checked_recorded.as_str()), (w.born_seq + 5, day(6).as_str()));
}

// ---- the high-water --------------------------------------------------------------------------------------------

/// As of now: the highest order number of any version of the lineage's functions (`fn_seq` of 0.6.5), the latest
/// binding of its names, the latest validation of its hosts; an empty lineage or an unknown function is 0.
fn the_high_water_per_function_as_of_now(b: Backend) {
    let w = World::new(b);
    let hw = w.hw(None);
    assert_eq!(hw.fn_seq, w.s.fn_seq(&w.f).unwrap(), "f's own high-water");
    assert_eq!(hw.name_tx, day(1), "NAME_F was bound at day 1");
    assert_eq!(hw.host_at, VALIDATED_AT);
    let both = lineage_of(&[&w.f, &w.g], &[]);
    let fg = w.s.high_water(&both, None).unwrap();
    assert_eq!(fg.fn_seq, w.s.fn_seq(&w.f).unwrap().max(w.s.fn_seq(&w.g).unwrap()), "the highest of the functions");
    let none = w.s.high_water(&Lineage::default(), None).unwrap();
    assert_eq!((none.fn_seq, none.name_tx.as_str(), none.host_at.as_str()), (0, "", ""), "an empty lineage");
    let unknown = lineage_of(&[&"ab".repeat(32)], &[]);
    assert_eq!(w.s.high_water(&unknown, None).unwrap().fn_seq, 0, "a function with no version");
    assert!(!w.moved_now(), "nothing written since the check");
}

/// As of a past instant T: the highest order number among the lineage's versions recorded at or before T (and the
/// latest such recording), the bindings at or before T.
fn the_high_water_as_of_a_past_recorded_time(b: Backend) {
    let w = World::new(b);
    put_member(&w.s, &kcell(&w.f, 1), "1.5", &day(4), &day(4));
    put_member(&w.s, &kcell(&w.f, 3), "3", &day(6), &day(6));
    w.s.bind_name(NAME_F, &w.g, &day(5)).unwrap();
    let versions: Vec<_> =
        [1, 2, 3].iter().flat_map(|k| w.s.versions(&kcell(&w.f, *k).id(), FIRST, END).unwrap()).collect();
    let want = |t: &str| {
        let upto: Vec<_> = versions.iter().filter(|v| v.recorded.as_str() <= t).collect();
        (
            upto.iter().map(|v| v.seq).max().unwrap_or(0),
            upto.iter().map(|v| v.recorded.clone()).max().unwrap_or_default(),
        )
    };
    for t in [FIRST.to_string(), day(1), day(2), day(4), day(5), day(6), END.to_string()] {
        let hw = w.hw(Some(&t));
        assert_eq!((hw.fn_seq, hw.fn_recorded.clone()), want(&t), "as of {t}");
        let name = if t.as_str() >= day(5).as_str() {
            day(5)
        } else if t.as_str() >= day(1).as_str() {
            day(1)
        } else {
            String::new()
        };
        assert_eq!(hw.name_tx, name, "the binding as of {t}");
    }
    // Versions of g do not count for f.
    put_member(&w.s, &kcell(&w.g, 2), "8", &day(7), &day(7));
    assert_eq!(w.hw(Some(END)).fn_seq, want(END).0);
}

/// A past read before a write is unaffected by it; after it, the write is seen (section 2, "a held read, current or
/// past", and the guard `a_past_read_after_a_write_answers_with_the_write`).
fn a_past_high_water_before_and_after_a_write(b: Backend) {
    let w = World::new(b);
    let c = w.check();
    let before = [w.hw(Some(&day(2))), w.hw(Some(&day(3)))];
    put_member(&w.s, &kcell(&w.f, 1), "1.5", &day(4), &day(4));
    assert_eq!([w.hw(Some(&day(2))), w.hw(Some(&day(3)))], before, "as of before the write: unchanged");
    assert!(!moved(&c, &w.hw(Some(&day(3)))), "a read as of day 3 keeps the version");
    assert!(moved(&c, &w.hw(Some(&day(4)))), "a read as of the write's recording sees it");
    assert!(moved(&c, &w.hw(None)), "and a current read");
}

// ---- what moves it, and what does not --------------------------------------------------------------------------

fn a_correction_moves_it(b: Backend) {
    let w = World::new(b);
    put_member(&w.s, &kcell(&w.f, 2), "2.5", &day(3), &day(3));
    assert!(w.moved_now());
}

fn a_new_slice_member_moves_it(b: Backend) {
    let w = World::new(b);
    put_member(&w.s, &kcell(&w.f, 3), "3", &day(3), &day(3));
    assert!(w.moved_now());
}

/// A write outside the lineage: another function's version, another name's binding, a computed version (computed
/// functions are left out of every summary, so a public read's own writes move no high-water; arm A).
fn an_unrelated_write_or_a_computed_version_does_not_move_it(b: Backend) {
    let w = World::new(b);
    let hw0 = w.hw(None);
    put_member(&w.s, &kcell(&w.g, 1), "9.5", &day(3), &day(3));
    put_member(&w.s, &kcell(&w.g, 7), "7", &day(3), &day(3));
    w.s.bind_name(NAME_G, &w.f, &day(3)).unwrap();
    let r3 = w.computed_receipt("111", &day(3));
    w.s.put_computed_checked(&w.cell, &day(3), &r3, &w.lineage, (max_seq(&w.db), &day(3))).unwrap();
    let r4 = w.computed_receipt("112", &day(4));
    w.s.put_computed(&w.cell, &day(4), &r4).unwrap();
    assert_eq!(w.hw(None), hw0, "the high-water of {{f, NAME_F}} has not moved");
    assert!(!w.moved_now());
}

/// A withdrawal is a version of its cell: it moves its function's high-water.
fn a_withdrawal_moves_it(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let fx = s.put_descriptor(&fx_rate_descriptor()).unwrap();
    let t0 = "2024-03-10T12:00:00.000000Z";
    let tw = "2024-03-15T16:00:00.000000Z"; // the withdrawal vectors' tx
    let r0 = stored_number_at("1.0892", t0);
    let usd = Receipt::from_json(&r0).unwrap().cell().id();
    let v0 = s.put_receipt(&r0).unwrap();
    s.put_version(&usd, t0, &v0).unwrap();
    let at = "2024-03-12T00:00:00.000000Z";
    let bytes = lineage_with(&[&v0], "108.92", at, at);
    let cell = Receipt::from_json(&bytes).unwrap().cell().id();
    let rh = s.put_receipt(&bytes).unwrap();
    let lineage = Lineage {
        fns: vec![fx.clone()],
        names: vec![],
        name_fns: vec![],
        hosts: vec!["rates.example.org".to_string()],
        input_licences: vec![],
    };
    s.put_computed_checked(&cell, at, &rh, &lineage, (max_seq(&db), at)).unwrap();
    let c = held(&s, &cell, at).unwrap().1.unwrap();
    assert!(!moved(&c, &s.high_water(&lineage, None).unwrap()));
    let wbytes = input(&vector("receipt/withdrawn-primary"));
    let wh = s.put_receipt(&wbytes).unwrap();
    assert_eq!(Withdrawal::from_json(&wbytes).unwrap().cell().id(), usd);
    s.put_version(&usd, tw, &wh).unwrap();
    assert!(moved(&c, &s.high_water(&lineage, None).unwrap()), "the withdrawal moved fx_rate's high-water");
}

/// A backfill: signed at day 3, before the check's recorded day 5, but recorded at day 6. The order number catches it
/// now; as of day 5 it was not in the store, so a past read as of day 5 is unaffected; as of day 6 it is seen.
fn a_backfill_signed_earlier_recorded_later_moves_it(b: Backend) {
    let w = World::new(b);
    w.clock.set(&day(5));
    w.s.record_checked(&w.cell, &day(2), &day(2), max_seq(&w.db), &day(5)).unwrap();
    let c = w.check();
    assert!(!w.moved_now());
    w.clock.set(&day(6));
    put_member(&w.s, &kcell(&w.f, 4), "4", &day(3), &day(3));
    let v = w.s.latest(&kcell(&w.f, 4).id()).unwrap().unwrap();
    assert_eq!(
        (v.tx.as_str(), v.recorded.as_str()),
        (day(3).as_str(), day(6).as_str()),
        "signed day 3, recorded day 6"
    );
    assert!(moved(&c, &w.hw(None)), "current: the backfill moved f");
    assert!(!moved(&c, &w.hw(Some(&day(5)))), "as of day 5 the backfill was not recorded");
    assert!(moved(&c, &w.hw(Some(&day(6)))), "as of day 6 it was");
    assert_eq!(w.hw(Some(&day(6))).fn_recorded, day(6));
}

/// A rebinding of a name the lineage resolved moves it; a rebinding of another name does not.
fn a_rebinding_moves_it(b: Backend) {
    let w = World::new(b);
    w.s.bind_name(NAME_G, &w.f, &day(3)).unwrap();
    assert!(!w.moved_now(), "another name");
    w.s.bind_name(NAME_F, &w.g, &day(4)).unwrap();
    assert!(w.moved_now(), "NAME_F now resolves to g");
}

/// A rebinding written after the check but carrying an earlier tx (bindings take any tx after the name's latest).
/// Section 2: "the high-water for a name is the recorded time of its latest binding ... compared with the recorded
/// time of checked_at". The binding is written with the store's clock at day 6, after the check of day 5, so it is
/// recorded at day 6 (max of its tx and the clock, as a version is) and must show as moved, now and as of day 6, but
/// not as of day 5 (it was not recorded then).
fn a_backdated_rebinding_written_after_the_check_moves_it(b: Backend) {
    let w = World::new(b);
    w.clock.set(&day(5));
    w.s.record_checked(&w.cell, &day(2), &day(2), max_seq(&w.db), &day(5)).unwrap();
    assert!(!w.moved_now());
    // Written after the check (the store's clock at day 6); its tx, day 3, is after NAME_F's day-1 binding and
    // before day 5. It is recorded at day 6.
    w.clock.set(&day(6));
    w.s.bind_name(NAME_F, &w.g, &day(3)).unwrap();
    assert_eq!(
        w.s.resolve_name(NAME_F, &day(5)).unwrap().as_deref(),
        Some(w.g.as_str()),
        "the answer as of day 5 changed"
    );
    assert!(w.moved_now(), "a rebinding recorded after the check, whatever its tx");
    let c = w.check();
    assert!(!moved(&c, &w.hw(Some(&day(5)))), "as of day 5 the rebinding was not recorded");
    assert!(moved(&c, &w.hw(Some(&day(6)))), "as of day 6 it was");
}

/// A write by another connection (another store of the database) or by raw SQL with no store code moves it too: the
/// high-water is read from the database, not from this process.
fn a_writer_in_another_connection_moves_it(b: Backend) {
    let w = World::new(b);
    let other = w.db.open_again();
    put_member(&other, &kcell(&w.f, 1), "1.25", &day(3), &day(3));
    assert!(w.moved_now(), "another store's write");
    w.s.record_checked(&w.cell, &day(2), &day(2), max_seq(&w.db), &day(3)).unwrap();
    assert!(!w.moved_now(), "rechecked");
    let c5 = kcell(&w.f, 5);
    let h = w.s.put_receipt(&slice_receipt(&c5, "5", &day(4), &day(4))).unwrap();
    w.db.raw_version(&c5.id(), &day(4), &h).unwrap();
    assert!(w.moved_now(), "a raw insert");
}

// ---- record_checked --------------------------------------------------------------------------------------------

/// The check moves forward only: a later recheck moves both values; an older one (a slow reader finishing after a
/// faster one) moves neither back. The born values never move. A key with no row gets no row.
fn record_checked_moves_forward_only_never_back(b: Backend) {
    let w = World::new(b);
    let s0 = w.born_seq;
    let c0 = w.check();
    w.s.record_checked(&w.cell, &day(2), &day(2), s0 + 10, &day(8)).unwrap();
    let c = w.check();
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (s0 + 10, day(8).as_str()), "moved forward");
    assert_eq!((c.born_seq, c.born_recorded.as_str()), (s0, day(2).as_str()), "born stays");
    w.s.record_checked(&w.cell, &day(2), &day(2), s0 + 3, &day(4)).unwrap();
    let c = w.check();
    assert_eq!((c.checked_seq, c.checked_recorded.as_str()), (s0 + 10, day(8).as_str()), "an older recheck: not back");
    w.s.record_checked(&w.cell, &day(2), &day(2), s0 + 3, &day(9)).unwrap();
    let c = w.check();
    assert!(c.checked_seq >= s0 + 10, "the order number never goes back: {}", c.checked_seq);
    assert!(
        c.checked_recorded.as_str() >= day(8).as_str(),
        "the recorded time never goes back: {}",
        c.checked_recorded
    );
    w.s.record_checked(&w.cell, &day(2), &day(2), s0 + 20, &day(7)).unwrap();
    let c = w.check();
    assert!(c.checked_seq >= s0 + 10 && c.checked_recorded.as_str() >= day(8).as_str(), "{c:?}");
    // No row for a key without a version or a check.
    let before = w.check();
    let _ = w.s.record_checked(&w.cell, &day(9), &day(9), s0 + 30, &day(9));
    assert_eq!(w.db.count("computed_checks"), 1);
    assert_eq!(w.check(), before, "another key's recheck moves nothing");
    assert_eq!(before.born_seq, c0.born_seq);
}

/// A recheck that finds the version fresh makes the next comparison fresh again (the cell is checked once per write,
/// not once per reader).
fn a_recheck_makes_it_fresh_again(b: Backend) {
    let w = World::new(b);
    put_member(&w.s, &kcell(&w.f, 2), "2.5", &day(3), &day(3));
    assert!(w.moved_now());
    w.s.record_checked(&w.cell, &day(2), &day(2), max_seq(&w.db), &day(3)).unwrap();
    assert!(!w.moved_now());
}

// ---- reads write nothing; storage is bounded -------------------------------------------------------------------

/// Every table's row count, the check rows, and (PostgreSQL) every sequence's value.
fn snapshot(db: &TestDb) -> Vec<String> {
    let tables = db.texts(db.pick(
        "SELECT tablename::text FROM pg_tables WHERE schemaname = 'public' ORDER BY 1",
        "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' ORDER BY 1",
    ));
    let mut out: Vec<String> = tables.iter().map(|t| format!("{}={}", t[0], db.count(&t[0]))).collect();
    out.extend(db.texts(
        "SELECT cell_id || '|' || tx || '|' || asof || '|' || CAST(born_seq AS TEXT) || '|' || born_recorded || '|' \
         || CAST(checked_seq AS TEXT) || '|' || checked_recorded FROM computed_checks ORDER BY 1",
    )
    .into_iter()
    .map(|r| r.join("")));
    if db.is_pg() {
        out.extend(
            db.texts("SELECT sequencename || ':' || coalesce(last_value, 0)::text FROM pg_sequences ORDER BY 1")
                .into_iter()
                .map(|r| r.join("")),
        );
    }
    out
}

/// A held read while fresh (the version, its check, the high-water current and past, the horizon) writes nothing:
/// no row, no check moved, no counter.
fn nothing_is_written_by_a_read_when_fresh(b: Backend) {
    let w = World::new(b);
    let before = snapshot(&w.db);
    let marker = w.s.change_marker().unwrap();
    for _ in 0..5 {
        let (v, c) = held(&w.s, &w.cell, &day(2)).unwrap();
        assert_eq!(v.receipt_hash, w.rh);
        let c = c.unwrap();
        assert!(!moved(&c, &w.hw(None)));
        assert!(!moved(&c, &w.hw(Some(&day(2)))));
        let _ = w.s.seq_horizon().unwrap();
    }
    assert_eq!(snapshot(&w.db), before, "a read wrote");
    assert_eq!(w.s.change_marker().unwrap(), marker, "a read moved the change marker");
}

/// The storage of a held version is one row whatever the number of rechecks: each moves the row in place.
fn storage_per_held_version_is_one_row_updated_in_place(b: Backend) {
    let w = World::new(b);
    let tables_before: Vec<String> = snapshot(&w.db).into_iter().filter(|l| l.contains('=')).collect();
    for i in 1..=100 {
        w.s.record_checked(
            &w.cell,
            &day(2),
            &day(2),
            w.born_seq + i,
            &format!("2024-04-01T00:00:{:02}.{:06}Z", i % 60, i),
        )
        .unwrap();
    }
    let tables_after: Vec<String> = snapshot(&w.db).into_iter().filter(|l| l.contains('=')).collect();
    assert_eq!(tables_after, tables_before, "no table gained a row");
    assert_eq!(w.db.count("computed_checks"), 1);
    assert_eq!(w.check().checked_seq, w.born_seq + 100);
}

// ---- the horizon -----------------------------------------------------------------------------------------------

/// With no writer open the horizon is at or above every committed version's order number, and no version above it is
/// committed; a version still being written (another connection's open transaction) is above the horizon, so a check
/// born at the horizon never passes it.
fn seq_horizon_stays_below_a_version_still_being_written(b: Backend) {
    let w = World::new(b);
    let h = w.s.seq_horizon().unwrap();
    assert_eq!(h, max_seq(&w.db), "no writer open: the highest committed order number");
    if b == Backend::Sqlite {
        return; // one writer at a time, in this process; nothing is in flight between statements
    }
    let c6 = kcell(&w.f, 6);
    let rh = w.s.put_receipt(&slice_receipt(&c6, "6", &day(5), &day(5))).unwrap();
    let mut open = w.db.pg().client();
    open.batch_execute("BEGIN").unwrap();
    let seq: i64 = open
        .query_one(
            "INSERT INTO versions (cell_id, tx, tx_at, receipt_hash) VALUES ($1, $2, $2::text::timestamptz, $3) RETURNING seq",
            &[&c6.id(), &day(5), &rh],
        )
        .unwrap()
        .get(0);
    let during = w.s.seq_horizon().unwrap();
    assert!(during < seq, "the horizon {during} must be below the open writer's {seq}");
    open.batch_execute("COMMIT").unwrap();
    let after = w.s.seq_horizon().unwrap();
    assert!(after >= seq, "committed: the horizon {after} reaches {seq}");
}

backends!(
    the_migration_is_21_or_17_and_adds_no_trigger_and_no_foreign_key,
    the_migrated_database_has_no_new_trigger_and_no_foreign_key,
    the_migration_applies_on_a_store_with_rows_and_old_versions_have_no_check,
    a_check_row_round_trips_with_born_and_checked_values,
    put_computed_checked_refuses_and_conflicts_without_writing,
    the_high_water_per_function_as_of_now,
    the_high_water_as_of_a_past_recorded_time,
    a_past_high_water_before_and_after_a_write,
    a_correction_moves_it,
    a_new_slice_member_moves_it,
    an_unrelated_write_or_a_computed_version_does_not_move_it,
    a_withdrawal_moves_it,
    a_backfill_signed_earlier_recorded_later_moves_it,
    a_rebinding_moves_it,
    a_backdated_rebinding_written_after_the_check_moves_it,
    a_writer_in_another_connection_moves_it,
    record_checked_moves_forward_only_never_back,
    a_recheck_makes_it_fresh_again,
    nothing_is_written_by_a_read_when_fresh,
    storage_per_held_version_is_one_row_updated_in_place,
    seq_horizon_stays_below_a_version_still_being_written,
);

// ---- PostgreSQL: the reads do not grow with the data -----------------------------------------------------------

mod pg_rows_read {
    use super::*;
    use datumesh_store::{PgStore, Store};

    /// Rows read from user tables and their indexes (sequential scans' tuples plus index entries), from the
    /// database's cumulative statistics. A new client each time, so the snapshot is fresh.
    fn rows_read(db: &PgDb) -> i64 {
        let mut c = db.client();
        c.query_one(
            "SELECT (SELECT coalesce(sum(seq_tup_read), 0) FROM pg_stat_user_tables)::bigint \
                  + (SELECT coalesce(sum(idx_tup_read), 0) FROM pg_stat_user_indexes)::bigint",
            &[],
        )
        .unwrap()
        .get(0)
    }

    /// Waits until no other backend is connected to the database (a closed backend has flushed its statistics).
    fn quiet(db: &PgDb) {
        let mut c = db.client();
        for _ in 0..200 {
            let n: i64 = c
                .query_one(
                    "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() AND pid <> pg_backend_pid()",
                    &[],
                )
                .unwrap()
                .get(0);
            if n == 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("backends still connected to {}", db.name);
    }

    /// The rows `f` reads through a store of one connection, opened and closed around it.
    fn measured(db: &PgDb, f: impl FnOnce(&PgStore)) -> i64 {
        quiet(db);
        let before = rows_read(db);
        quiet(db);
        {
            let s = db.bare_store_with(PoolOptions::new().max_size(1));
            f(&s);
        }
        quiet(db);
        rows_read(db) - before
    }

    struct Big {
        db: PgDb,
        f: String,
        cell: String,
        lineage: Lineage,
    }

    /// Function f with `n` members recorded at day 1, a correction of each at day 3, and one computed version (day 2)
    /// whose lineage is {f}.
    fn world(n: u32) -> Big {
        let db = PgDb::migrated();
        let f;
        let cell;
        let lineage;
        {
            let s = slice_store_pg(&db);
            f = s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "f")).unwrap();
            for tx in [day(1), day(3)] {
                let cells: Vec<_> = (0..n).map(|k| kcell(&f, k)).collect();
                let receipts: Vec<Vec<u8>> = cells.iter().map(|c| slice_receipt(c, "1", &tx, &tx)).collect();
                let ids: Vec<String> = cells.iter().map(|c| c.id()).collect();
                for chunk in (0..cells.len()).collect::<Vec<_>>().chunks(200) {
                    let writes: Vec<CellWrite> = chunk
                        .iter()
                        .map(|&i| CellWrite::new(&receipts[i], Some((ids[i].as_str(), tx.as_str()))))
                        .collect();
                    s.put_cells(&writes).unwrap();
                }
            }
            let input = s.put_receipt(&stored_number_at("1.1", &day(1))).unwrap();
            let bytes = lineage_with(&[&input], "110", &day(2), &day(2));
            cell = Receipt::from_json(&bytes).unwrap().cell().id();
            let rh = s.put_receipt(&bytes).unwrap();
            lineage = lineage_of(&[&f], &[]);
            s.put_computed_checked(&cell, &day(2), &rh, &lineage, (1, &day(2))).unwrap();
        }
        db.client().batch_execute("ANALYZE").unwrap();
        Big { db, f, cell, lineage }
    }

    fn costs(n: u32) -> [i64; 3] {
        let w = world(n);
        let _ = &w.f;
        let held = measured(&w.db, |s| {
            s.held_check(&w.cell, &day(2)).unwrap().unwrap().1.unwrap();
        });
        let now = measured(&w.db, |s| {
            s.high_water(&w.lineage, None).unwrap();
        });
        let past = measured(&w.db, |s| {
            s.high_water(&w.lineage, Some(&day(2))).unwrap();
        });
        [held, now, past]
    }

    /// 10 members against 1,000 (each with two versions): each read reads at most twice the rows, plus a constant.
    #[test]
    fn a_held_check_and_a_high_water_current_or_past_read_rows_that_do_not_grow_with_the_cells() {
        let small = costs(10);
        let big = costs(1000);
        let names = ["held_check", "high_water now", "high_water past"];
        let bad: Vec<String> = (0..3)
            .filter(|&i| big[i] > 2 * small[i] + 20)
            .map(|i| format!("{}: {} rows at 10 cells, {} at 1,000", names[i], small[i], big[i]))
            .collect();
        assert!(bad.is_empty(), "reads that grow with the data: {bad:?} (all: small {small:?}, big {big:?})");
    }
}
