//! Store 0.7.3 (additive), CONTRACT-patch-0.6.1 item 6 (decided 28 Nov, "item 6's marker"): one O(1) change marker,
//! so that a periodic job of the mesh asks "did anything change?" without reading data.
//!
//! ```text
//! pub struct ChangeMarker { pub catalogue: u64, pub writes: u64 }   // Clone, Copy, Debug, PartialEq, Eq
//! fn change_marker(&self) -> Result<ChangeMarker>;                  // default: Error::Unsupported
//! ```
//!
//! * `catalogue` moves on any write to `catalog_entries`, `descriptors`, `listings` or `listed_hosts`, and (decided 28 Nov,
//!   after the test writer's reading) to the name and class bindings and the dictionary values (`key_values`);
//! * `writes` moves on any receipt, cell or version written (stored versions and computed versions);
//! * both are kept by triggers in a one-row table, migration 20 (PostgreSQL) / 16 (SQLite), new files only. So a
//!   write by another connection or process, even in raw SQL with no store code, moves them too;
//! * a read never moves them, and a quiet period leaves them as they are.
//!
//! What is pinned where the decision leaves it open: "moves" is "is greater than before" (not by how much);
//! a cell, receipt or version write leaves `catalogue` as it is (otherwise the catalogue jobs would rebuild on every cell
//! written); a write that changes nothing (an idempotent put) is not pinned either way. Both backends. Failing on the
//! test commit (the method is `Unsupported`, there is no migration 20 / 16).

#[macro_use]
mod common;

use std::collections::BTreeMap;

use common::*;
use datumesh_core::{Receipt, Type};
use datumesh_store::{
    migrate, CatalogEntry, CatalogKind, CatalogSource, ChangeMarker, KeyValue, ListedHost, Listing, SubjectKeys,
};

const SRC: &str = "source.example";
const T1: &str = "2026-11-16T00:00:00.000000Z";

fn day(d: u32) -> String {
    format!("2024-03-{d:02}T00:00:00.000000Z")
}

fn marker(s: &TStore) -> ChangeMarker {
    s.change_marker().unwrap_or_else(|e| panic!("change_marker: {e:?}"))
}

fn entry(name: &str, description: &str) -> CatalogEntry {
    CatalogEntry {
        kind: CatalogKind::Function,
        name: name.to_string(),
        hash: None,
        label: "l".to_string(),
        description: description.to_string(),
        args: BTreeMap::new(),
        examples: "[]".to_string(),
        source: CatalogSource::Publisher,
        signed_by: Some("rates.example.org".to_string()),
    }
}

fn listing(name: &str, body: &str) -> Listing {
    let d = stored_descriptor(&[("date", Type::Date)], body);
    Listing {
        host: SRC.to_string(),
        name: name.to_string(),
        fn_hash: fn_hash_of(&d),
        subjects: vec![SubjectKeys::new("finance", "rate", "interest_rate", "gb")],
        descriptor: d,
        key_id: format!("{SRC}#k1"),
        label: "Bank Rate".to_string(),
        description: "The bank rate of the source.".to_string(),
        fetched_at: T1.to_string(),
        listed_at: T1.to_string(),
    }
}

/// The EUR/USD cell's id (the stored-number vector).
fn usd_cell() -> String {
    Receipt::from_json(&input(&vector("receipt/stored-number"))).unwrap().cell().id()
}

/// Runs `write` and checks that `catalogue` moved (`cat`) or not, and `writes` moved (`wr`) or not; `None` leaves
/// that counter unpinned.
fn after(s: &TStore, what: &str, cat: Option<bool>, wr: Option<bool>, write: impl FnOnce()) {
    let before = marker(s);
    write();
    let now = marker(s);
    assert!(now.catalogue >= before.catalogue && now.writes >= before.writes, "{what}: the counters only increase");
    if let Some(c) = cat {
        assert_eq!(now.catalogue > before.catalogue, c, "{what}: catalogue {before:?} -> {now:?}");
    }
    if let Some(w) = wr {
        assert_eq!(now.writes > before.writes, w, "{what}: writes {before:?} -> {now:?}");
    }
}

// ---- the migration -------------------------------------------------------------------------------------------------

fn migration_20_and_16_are_the_last_and_additive(b: Backend) {
    let ms = match b {
        Backend::Pg => migrate::MIGRATIONS,
        Backend::Sqlite => migrate::sqlite::MIGRATIONS,
    };
    let want = if b == Backend::Pg { 20 } else { 16 };
    // The marker's migration at its place; later releases add more after it (0.7.4 adds migration 21, the
    // freshness walk's computed_checks).
    let last = &ms[want as usize - 1];
    assert_eq!(last.version, want, "the marker's migration at its place");
    assert!(ms.len() as u32 >= want);
    assert!(last.name.starts_with(&format!("{want:04}_")) && last.name.ends_with(".sql"), "{}", last.name);
    // additive: no released table is dropped or rewritten, no existing row is deleted
    let sql = last.sql.to_lowercase();
    for bad in ["drop table", "delete from", "alter table versions", "alter table receipts", "alter table cells"] {
        assert!(!sql.contains(bad), "{}: `{bad}`", last.name);
    }
}

/// On a store migrated to the previous last migration (19 / 15) with rows in it, the migration applies alone and
/// changes no stored row; the marker then answers, and the next write moves it.
fn the_migration_applies_on_a_store_with_rows(b: Backend) {
    let db = TestDb::empty(b);
    let n_old = if b == Backend::Pg { 19 } else { 15 };
    let old: Vec<&migrate::Migration> = match b {
        Backend::Pg => migrate::MIGRATIONS[..n_old].iter().collect(),
        Backend::Sqlite => migrate::sqlite::MIGRATIONS[..n_old].iter().collect(),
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
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    let h = s.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    s.put_version(&usd_cell(), &day(1), &h).unwrap();
    let rows = |db: &TestDb| {
        (
            db.texts("SELECT name || '|' || description FROM catalog_entries ORDER BY name"),
            db.texts("SELECT cell_id || '|' || tx || '|' || receipt_hash FROM versions ORDER BY cell_id, tx"),
            db.count("receipts"),
            db.count("cells"),
        )
    };
    let before = rows(&db);
    let applied = match b {
        Backend::Pg => migrate::apply(&db.pg().bare_store()).unwrap(),
        Backend::Sqlite => migrate::sqlite::apply(&db.lite().store_with(datumesh_store::SqliteOptions::new())).unwrap(),
    };
    // The marker's migration first, then any later ones (0.7.4's migration 21).
    let n_all = match b {
        Backend::Pg => migrate::MIGRATIONS.len(),
        Backend::Sqlite => migrate::sqlite::MIGRATIONS.len(),
    } as u32;
    assert_eq!(applied, (n_old as u32 + 1..=n_all).collect::<Vec<_>>(), "the marker's migration and those after it");
    assert_eq!(rows(&db), before, "no stored row changes");
    let s = db.bare_store();
    let m0 = marker(&s);
    let h2 = s.put_receipt(&stored_number_with("1.2", &day(2), &day(2))).unwrap();
    s.put_version(&usd_cell(), &day(2), &h2).unwrap();
    assert!(marker(&s).writes > m0.writes, "a write after the migration moves the marker");
}

// ---- each kind of write ---------------------------------------------------------------------------------------------

fn the_catalogue_counter_moves_on_each_catalogue_write(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let w = Some(false);
    after(&s, "upsert_catalog (new)", Some(true), w, || {
        s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    });
    after(&s, "upsert_catalog (changed)", Some(true), w, || {
        s.upsert_catalog(&[entry("rates.example.org/a", "another description")]).unwrap();
    });
    after(&s, "put_descriptor", Some(true), w, || {
        s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "marker")).unwrap();
    });
    after(&s, "put_listing (new)", Some(true), w, || {
        s.put_listing(&listing(&format!("{SRC}/bank_rate"), "a")).unwrap();
    });
    after(&s, "put_listing (changed)", Some(true), w, || {
        s.put_listing(&listing(&format!("{SRC}/bank_rate"), "b")).unwrap();
    });
    after(&s, "set_listing_unreached", Some(true), w, || {
        assert!(s.set_listing_unreached(&format!("{SRC}/bank_rate"), Some(T1)).unwrap());
    });
    after(&s, "delete_listing", Some(true), w, || {
        assert!(s.delete_listing(&format!("{SRC}/bank_rate")).unwrap());
    });
    let host = ListedHost { host: SRC.into(), last_seen: Some("2026-11-16".into()), unreachable_since: None };
    after(&s, "put_listed_host (new)", Some(true), w, || {
        assert!(s.put_listed_host(&host).unwrap());
    });
    after(&s, "put_listed_host (changed)", Some(true), w, || {
        assert!(s.put_listed_host(&ListedHost { unreachable_since: Some(T1.into()), ..host.clone() }).unwrap());
    });
    after(&s, "delete_listed_host", Some(true), w, || {
        assert!(s.delete_listed_host(SRC).unwrap());
    });
}

/// Bindings and dictionary values are catalogue writes too (decided 28 Nov): a rebind to a stored descriptor, a class
/// binding, a closed binding, a new or changed dictionary value each move `catalogue`, and none moves `writes`.
fn the_catalogue_counter_moves_on_bindings_and_dictionary_values(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let name = "rates.example.org/fx_rate";
    let owner = "rates.example.org/verse";
    let d1 = s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "one")).unwrap();
    let d2 = s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "two")).unwrap();
    let class = test_class();
    let class_hash = put_test_class(&s, &class);
    s.upsert_catalog(&[entry(owner, "d")]).unwrap();
    let w = Some(false);
    after(&s, "bind_name (new)", Some(true), w, || {
        s.bind_name(name, &d1, &day(1)).unwrap();
    });
    after(&s, "bind_name (rebind to a stored descriptor)", Some(true), w, || {
        s.bind_name(name, &d2, &day(2)).unwrap();
    });
    after(&s, "close_binding", Some(true), w, || {
        s.close_binding(name, &day(3)).unwrap();
    });
    after(&s, "bind_class", Some(true), w, || {
        s.bind_class("rates.example.org/fx_pair", &class_hash, &day(4)).unwrap();
    });
    let kv = |label: &str| KeyValue { value: "Gen".to_string(), label: label.to_string(), aliases: vec![] };
    after(&s, "upsert_key_values (new)", Some(true), w, || {
        s.upsert_key_values(owner, "book", &[kv("Genesis")]).unwrap();
    });
    after(&s, "upsert_key_values (changed label)", Some(true), w, || {
        s.upsert_key_values(owner, "book", &[kv("The Book of Genesis")]).unwrap();
    });
}

fn the_writes_counter_moves_on_each_receipt_cell_or_version_write(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let cat = Some(false);
    let cell = usd_cell();
    let mut h1 = String::new();
    after(&s, "put_receipt (a new cell)", cat, Some(true), || {
        h1 = s.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    });
    after(&s, "put_version", cat, Some(true), || {
        s.put_version(&cell, &day(1), &h1).unwrap();
    });
    let mut h2 = String::new();
    after(&s, "put_receipt (a second receipt of the cell)", cat, Some(true), || {
        h2 = s.put_receipt(&stored_number_with("1.2", &day(2), &day(2))).unwrap();
    });
    after(&s, "put_computed", cat, Some(true), || {
        s.put_computed(&cell, &day(2), &h2).unwrap();
    });
    let bytes = stored_number_with("1.3", &day(3), &day(3));
    after(&s, "put_cells (receipt and version in one call)", cat, Some(true), || {
        s.put_cells(&[datumesh_store::CellWrite::new(&bytes, Some((cell.as_str(), day(3).as_str())))]).unwrap();
    });
    // slice members: a new cell of a function (the cells index) written with put_member
    let sdb = TestDb::migrated(b);
    let ss = slice_store(&sdb);
    let h = ss.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "w")).unwrap();
    let c = slice_cell("f", &h, &[("k", sc(Type::Number, "1"))]);
    after(&ss, "put_member (receipt and version of a new cell)", cat, Some(true), || {
        put_member(&ss, &c, "1", &day(1), &day(1));
    });
}

// ---- reads, quiet, other connections ---------------------------------------------------------------------------------

fn reads_and_a_quiet_period_leave_the_marker(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    let h = s.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    s.put_version(&usd_cell(), &day(1), &h).unwrap();
    s.put_listing(&listing(&format!("{SRC}/bank_rate"), "a")).unwrap();
    let m = marker(&s);
    assert_eq!(marker(&s), m, "reading the marker moves nothing");
    let _ = s.latest(&usd_cell()).unwrap();
    let _ = s.version_asof(&usd_cell(), &day(9)).unwrap();
    let _ = s.receipt(&h);
    let _ = s.receipts_many(&[h.as_str()]).unwrap();
    let _ = s.catalog_entries_all(100).unwrap();
    let _ = s.catalog_entries_with_facets().unwrap();
    let _ = s.catalog_summary().unwrap();
    let _ = s.listing(&format!("{SRC}/bank_rate")).unwrap();
    let _ = s.listings_of(SRC).unwrap();
    let _ = s.listed_hosts().unwrap();
    let _ = s.text_find("rates", 10).unwrap();
    assert_eq!(marker(&s), m, "reads move nothing");
    std::thread::sleep(std::time::Duration::from_secs(2));
    assert_eq!(marker(&s), m, "a quiet period moves nothing");
    // another store of the same database sees the same marker
    assert_eq!(marker(&db.open_again()), m, "the marker is the database's");
}

/// Writes made by another connection move the marker a store reads: another store of the database (its own pool), and
/// raw SQL from a connection that runs no store code (as another process's write: the triggers are in the database).
fn writes_by_another_connection_move_it(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    let other = db.open_again();
    after(&s, "upsert_catalog by another store", Some(true), None, || {
        other.upsert_catalog(&[entry("rates.example.org/b", "d")]).unwrap();
    });
    after(&s, "put_receipt by another store", None, Some(true), || {
        other.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    });
    after(&s, "raw SQL update of a catalogue entry", Some(true), None, || {
        db.exec("UPDATE catalog_entries SET description = 'changed by hand' WHERE name = 'rates.example.org/a'")
            .unwrap();
    });
    let h = other.put_receipt(&stored_number_with("1.2", &day(2), &day(2))).unwrap();
    after(&s, "raw SQL insert of a version", None, Some(true), || {
        db.raw_version(&usd_cell(), &day(2), &h).unwrap();
    });
}

// ---- no serialised writers (decided 28 Nov, after the first implementation) ---------------------------------------

/// Runs `write` on another thread while the PostgreSQL connection `open` holds a transaction that ran `held` (and is not
/// ended), and returns whether `write` finished within 2 s; the transaction is then rolled back and the thread joined.
fn finishes_beside(db: &TestDb, held: &str, write: impl FnOnce() + Send + 'static) -> bool {
    let mut open = db.pg().client();
    open.batch_execute(&format!("BEGIN; {held}")).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let t = std::thread::spawn(move || {
        write();
        let _ = tx.send(());
    });
    let done = rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok();
    open.batch_execute("ROLLBACK").unwrap();
    t.join().unwrap();
    done
}

/// On PostgreSQL the marker holds no lock that every writer waits on (each counter a sequence bumped by statement
/// triggers): while one connection has written receipts, cells and versions in a transaction it has not ended, another
/// connection's receipt (a new cell of another function, so no row both need) commits at once. The open writer's
/// statements are empty inserts: they fire the tables' statement triggers (the marker's) and no row trigger (the version
/// sequence's advisory lock, which serialises version writers by design, is not the marker's). SQLite has one writer
/// at a time anyway: nothing to test there.
fn a_cell_writer_in_an_open_transaction_blocks_no_other_writer(b: Backend) {
    if b == Backend::Sqlite {
        return;
    }
    let db = TestDb::migrated(b);
    let s = db.store();
    let ss = slice_store(&db);
    let h = ss.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "beside")).unwrap();
    let c = slice_cell("f", &h, &[("k", sc(Type::Number, "1"))]);
    let bytes = slice_receipt(&c, "1", &day(1), &day(1));
    let held = "INSERT INTO receipts SELECT * FROM receipts WHERE false; \
                INSERT INTO cells SELECT * FROM cells WHERE false; \
                INSERT INTO versions SELECT * FROM versions WHERE false;";
    let other = s.clone();
    let done = finishes_beside(&db, held, move || {
        other.put_receipt(&bytes).unwrap();
    });
    assert!(done, "a receipt write waited for another connection's open transaction of receipts, cells and versions");
    assert!(marker(&s).writes > 0);
}

/// The same for the catalogue: while one connection has changed a catalogue entry in an open transaction, another
/// connection's write of another entry commits at once.
fn a_catalogue_writer_in_an_open_transaction_blocks_no_other_writer(b: Backend) {
    if b == Backend::Sqlite {
        return;
    }
    let db = TestDb::migrated(b);
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    let held = "UPDATE catalog_entries SET description = 'held open' WHERE name = 'rates.example.org/a';";
    let other = s.clone();
    let done = finishes_beside(&db, held, move || {
        other.upsert_catalog(&[entry("rates.example.org/b", "d")]).unwrap();
    });
    assert!(done, "a catalogue write waited for another connection's open catalogue transaction");
}

fn the_marker_needs_no_rows_and_starts_somewhere(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.bare_store();
    let m = marker(&s);
    assert_eq!(marker(&s), m, "an empty store answers, and answers the same");
}

// ---- derived counts and writers in flight (decided 28 Nov, after the second implementation) ----------------------

/// `key_values.n_cells` is derived, not catalogue content: a refresh of the value counts moves neither counter (else
/// the mesh's value counts and generic words would be due again after each refresh of their own).
fn refreshing_the_value_counts_moves_neither_counter(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    let owner = "rates.example.org/verse";
    s.upsert_catalog(&[entry(owner, "d")]).unwrap();
    let kv = KeyValue { value: "Gen".to_string(), label: "Genesis".to_string(), aliases: vec![] };
    s.upsert_key_values(owner, "book", &[kv]).unwrap();
    s.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    after(&s, "refresh_value_counts", Some(false), Some(false), || {
        s.refresh_value_counts().unwrap();
    });
    after(&s, "refresh_value_counts again", Some(false), Some(false), || {
        s.refresh_value_counts().unwrap();
    });
}

/// With every write committed and no transaction open, nothing is in flight.
fn with_no_writer_open_nothing_is_in_flight(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    s.put_receipt(&stored_number_with("1.1", &day(1), &day(1))).unwrap();
    let _ = marker(&s);
    assert_eq!(s.writers_in_flight().unwrap(), None);
}

/// On PostgreSQL a writer whose transaction is open when the marker is read is in flight, and finished once it
/// commits. A transaction that only read is not a writer. On SQLite the counters commit with the writer: `None` and
/// `true` always.
fn a_writer_open_when_the_marker_is_read_is_in_flight_until_it_ends(b: Backend) {
    let db = TestDb::migrated(b);
    let s = db.store();
    s.upsert_catalog(&[entry("rates.example.org/a", "d")]).unwrap();
    if b == Backend::Sqlite {
        assert_eq!(s.writers_in_flight().unwrap(), None);
        assert!(s.writers_finished(0).unwrap() && s.writers_finished(u64::MAX).unwrap());
        return;
    }
    let mut reader = db.pg().client();
    reader.batch_execute("BEGIN; SELECT count(*) FROM catalog_entries;").unwrap();
    let _ = marker(&s);
    assert_eq!(s.writers_in_flight().unwrap(), None, "a transaction that only read is not in flight");
    reader.batch_execute("ROLLBACK").unwrap();

    let mut open = db.pg().client();
    open.batch_execute("BEGIN; UPDATE catalog_entries SET description = 'open' WHERE name = 'rates.example.org/a';")
        .unwrap();
    let _ = marker(&s);
    let h = s.writers_in_flight().unwrap().expect("the open writer is in flight");
    assert!(!s.writers_finished(h).unwrap(), "the open writer has not finished");
    open.batch_execute("COMMIT").unwrap();
    assert!(s.writers_finished(h).unwrap(), "the writer committed: finished");
    let _ = marker(&s);
    assert_eq!(s.writers_in_flight().unwrap(), None);

    // a rollback ends a writer too
    open.batch_execute("BEGIN; UPDATE catalog_entries SET description = 'gone' WHERE name = 'rates.example.org/a';")
        .unwrap();
    let h = s.writers_in_flight().unwrap().expect("in flight");
    open.batch_execute("ROLLBACK").unwrap();
    assert!(s.writers_finished(h).unwrap(), "a rolled-back writer has finished");
}

/// On PostgreSQL the marker's triggers run after their statement (decided 28 Nov): a statement that wrote rows has a
/// transaction id before it moves a counter, so a writer counted in the marker is always in flight or committed.
fn the_marker_triggers_run_after_the_statement(b: Backend) {
    if b == Backend::Sqlite {
        return;
    }
    let db = TestDb::migrated(b);
    let mut c = db.pg().client();
    let rows = c
        .query(
            "SELECT trigger_name, action_timing, action_orientation FROM information_schema.triggers \
              WHERE trigger_name LIKE '%change_marker%'",
            &[],
        )
        .unwrap();
    assert!(rows.len() >= 11, "the marker's triggers: {}", rows.len());
    for r in rows {
        let (n, t, o): (String, String, String) = (r.get(0), r.get(1), r.get(2));
        assert_eq!((t.as_str(), o.as_str()), ("AFTER", "STATEMENT"), "{n}");
    }
}

backends!(
    migration_20_and_16_are_the_last_and_additive,
    the_migration_applies_on_a_store_with_rows,
    the_catalogue_counter_moves_on_each_catalogue_write,
    the_catalogue_counter_moves_on_bindings_and_dictionary_values,
    the_writes_counter_moves_on_each_receipt_cell_or_version_write,
    reads_and_a_quiet_period_leave_the_marker,
    writes_by_another_connection_move_it,
    the_marker_needs_no_rows_and_starts_somewhere,
    a_cell_writer_in_an_open_transaction_blocks_no_other_writer,
    a_catalogue_writer_in_an_open_transaction_blocks_no_other_writer,
    refreshing_the_value_counts_moves_neither_counter,
    with_no_writer_open_nothing_is_in_flight,
    a_writer_open_when_the_marker_is_read_is_in_flight_until_it_ends,
    the_marker_triggers_run_after_the_statement,
);
