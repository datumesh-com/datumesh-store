# Changelog

All notable changes to `datumesh-store` and `datumesh-store-cli`.

## Unreleased

- **`SqliteOptions::sqlite_cache_mb(mb)`** (provisional): the memory in which each connection keeps the pages it has read; SQLite's own 2 MB when it is not set,
  as before. It is for each connection, and up to `max_size` (8) stay open when idle. Nothing in the file changes; no migration.
- **The rows by value** (SPEC 15.13; provisional; **migration 24, SQLite 20: back up first**, an earlier `migrate` refuses the database afterwards). A
  value slice `{"cell", "value"}` is read as any other by `slice_members`, `slice_values`, `slice_member_hashes`, `slice_seq` (which moves
  when a row comes in, leaves, is withdrawn or is recorded late, and not when it moves between two other values) and
  `slice_changed_after`; the paged and limited reads refuse it. New: `Store::slice_departed_latest`, the latest times of what left the value; `Store::cell_values`, every value a cell's versions
  recorded; `Store::value_candidates`, how many cells a read by value looks at. The new table `cell_values` is written by the database's
  own trigger on the versions, so a program of an earlier release that is still running on the database writes it too.
- **A slice at keys** (provisional): `KeySet`, `Store::slice_values_at`, `slice_seq_at`, `slice_changed_after_at` and `slice_withdrawn_latest_at` read a slice of cells only
  at a set of keys of some of its open arguments. `Store::put_keyed_reads` and `keyed_read` (`KeyedRead`) record, for a computed
  receipt, which of its slice entries was read so, in the new table `keyed_reads`: the entry alone does not say. The trait's default of every new method is `Error::Unsupported`.
- **Fixed: every stored version has its function mark, whoever writes it** (migration 24, SQLite 20). The marks say whether a held figure is still right as
  of a named past time. They were written by the store alone, so a version written by a release before 0.7.4 still running on a migrated
  database, or with plain SQL, was not seen: a read as of a named time gave the held value. A trigger on `versions` writes them now, and the migration
  adds the missing ones. Reads as of now were not touched by it.
- **Fixed: `Store::slice_withdrawn_latest` gives the latest `tx` and the latest `asof`, each by itself**, as SPEC 8.2 asks. It gave the `asof` of the withdrawal
  with the latest `tx`: with one withdrawal signed ahead and a later plain one, a computed receipt's `asof` came out too early.
- **`Store::bound_functions(fn_name, asof)`** (provisional): every function hash a name was ever bound to by a binding that began at or before `asof`, closed ones included, each once, in the order they first began. An engine asks it whether a function read by that name can stop (SPEC 15.12). One statement in both stores, no migration; the trait's default walks back with `resolve_binding` and does not see past a gap.
- **`Store::standing(lineage, asof, current)`**: the high-water of a lineage and, in the same statement, whether each of its names still resolves to the function it resolved to. In a store without a recording clock a binding is recorded at its own `tx`, so one of the past that is stored after a computation looked already seen (`name_tx`); what a name means is judged now, not when it was bound. `high_water` is unchanged; no migration.
- **`Store::put_computed_many(items)`**, with `ComputedWrite` and `ComputedOutcome`: many computed versions with their checks in one transaction, one outcome for each (written, or a conflict that leaves the others). The trait's default loops over `put_computed_checked`.
- **PostgreSQL: a deadlock between two writers of the same rows is made again**, in `put_cells` and `put_computed_many` (one transaction each, all or nothing), at most twice; before, one of the two calls failed with 40P01. `put_computed_many` also writes its items in one order.
- **`Store::bind_class` accepts a method that is already bound to its function from the same `tx`** and leaves that binding as it is; it was `Error::NotLater`. A home that had read one method of another mesh's class by itself could never hold the class afterwards. Any other binding at or after `tx` is refused as before. No migration.
- **`Lineage::hosts` may name the publishers of computed cells too** (datumesh-engine 0.8.2: those under a licence that is not open, whose declarations count, SPEC 8.5). The mark of a check now begins with `3`: a check marked `1` (0.8.3) or `2` (a build between) is not handed out, as 0.8.3 does not hand out this one; its version is walked once. No migration; the comment in migration 23 names the first form.
- **`Store::held_figures(after, limit)`**, with `HeldFigure`: the latest computed version of each cell, by cell id, for a check of what is held. The trait's default is `Error::Unsupported`; both stores implement it. No migration.
- **`Store::record_checked_many(items)`**, with `CheckMove`: moves many lineage checks in one transaction (`record_checked` is a commit each), widening those whose proof rested on more. A check that another process moved or wrote since it was read is left as it is. The trait's default is `Error::Unsupported`; both stores implement it. No migration.
- **`Store::widen_check(cell_id, tx, asof, lineage, checked)`**: moves a version's check as `record_checked` does and adds to it what the proof rested on and it does not name yet. An engine that kept a version because its value came out equal moved the check with the functions the version was first computed from, and a later change of a new input was not seen: a stale value for good (repaired in the engine). The mark of a check now begins with `3`: one marked `2`, moved by a build before the repair, is not handed out; its version is walked once. The checks of 0.7.4 to 0.8.2 have no mark and are not handed out either (migration 23). The trait's default is `Error::Unsupported`; both stores implement it. No migration.
- **`Store::class_bindings_from(at)`.** For each class name the binding as of `at` and every later one, as (name, `tx`, class hash), the hash `None` for a close; by name, then `tx`. One statement. datumesh-http keeps it in memory, following `change_marker`, to say what points at a class. The trait's default is `Error::Unsupported`; both stores implement it. No migration.

## 0.8.3 (2026-12-25)

**Back up the database before migrating:** `migrate` of 0.8.2 and earlier refuses it afterwards (`the database has migration 23, which this
version does not know`; 19 on SQLite).

- **Lineage checks of earlier releases are no longer trusted** (migration 23; SQLite 19). A check written by 0.7.4 to 0.8.2 could keep a stale computed value: one born after a version its computation had not read, over a version signed ahead whose time had come since, or moved on although the value had come to rest on other inputs than the check names (repaired in datumesh-engine 0.8.2, which requires this version). `computed_checks` gains the column `mark`; `held_check` hands out only a check this release made and last moved, so an earlier release that still writes to the store is covered too. Such a version is walked once at its next read, and its new check takes the old row. Receipts, versions and the old rows are unchanged. The migration adds one column with a default: no table is rewritten.

## 0.8.2 (2026-12-22)

Patch (item 8 of datumesh-local 0.7.1): a default build can keep the descriptor of a Python function.

- **`Store::put_descriptor_hashed(bytes, expected_hash)`.** Stores a descriptor without the descriptor schema parse (which refuses `lang: python` when core's `python` feature is off), after checking that the SHA-256 of its JCS form equals `expected_hash`. Same rows as `put_descriptor` (descriptor and `descriptor_inputs`). A wrong hash or bytes that are not JSON are refused and nothing is stored. The trait's default is `Error::Unsupported`; `SqliteStore` implements it, `PgStore` keeps the default. `put_descriptor` is unchanged. `public-api.txt` gains the method (on `Store`, `SqliteStore` and `PgStore`); no migration.

- **`Store::seq_taken()`.** The highest order number taken so far, by a committed version or by one still being written (a number taken by a transaction that later rolled back counts too); `None` when the store cannot tell, which is the trait's default. `PgStore` reads `versions_seq` (`last_value`, or one less when not yet called), whatever writers are open; `SqliteStore` returns its `seq_horizon` (one writer). `public-api.txt` gains the method; no migration.

## 0.8.1 (2026-12-13)

Patch: `SqliteStore` overrides `Store::put_cells` (piece 3, CONTRACT-piece3-final.md). No new API; `public-api.txt` does not change; no migration.

Measured, with datumesh-local 0.6.1's `import-table --publish` of a 100,000-row table into a fresh home (release build, 2 CPUs, 4 GB): a median of 375 cells a second over 5 runs (363–393), against 165 over 3 runs (161–166) with store 0.8.0 and local 0.6.0. That is 2.3 times, not the 3–4 times the profile had suggested.

- **One transaction a call.** One `BEGIN IMMEDIATE`..`COMMIT` per `put_cells` call, each item under a savepoint, committed with the store's sync setting (so durable when the call returns, unless the store was opened with `durable(false)`). A 1,000-cell call, which http 0.7.0 makes, was 2,000 commits through the trait's default.
- **The default's results.** The same hashes, rows and errors as the default's loop (`put_receipt`, then `put_version`, in item order). The first failing item ends the call: the items before it are kept, nothing after it is written, and its error is the call's. One deliberate difference: the failing item leaves nothing of itself, so its receipt is rolled back with it (the default's loop keeps a receipt whose version failed).
- **Less work a cell.** Each receipt is parsed once, and its fields go to the version write instead of the stored bytes being read and parsed again. The schema probes and the signers' key documents are read once a call, not once a cell.
- **Verified on threads.** The receipts are verified on worker threads before the transaction (a receipt already stored is still not refused for a bad signature, as before; a suspended namespace is still refused).
- **PostgreSQL** keeps its own `put_cells` (one transaction since 0.4.3).

## 0.8.0 (2026-12-12)

Built against datumesh-core 0.4.0 from crates.io (no path or patch dependency; `Cargo.lock` pins it).

Minor: includes 0.7.4's freshness walk (below), and adds the units, integer, year and month types (CONTRACT-units-year-integer 6.3; datumesh-core 0.4.0, spec-0.7.3). Requires datumesh-core 0.4.0, whose `Type` and `Scalar` gained three variants (`integer`, `year`, `month`); both are `#[non_exhaustive]` from that release, so a later type is additive. Migrations 22 (PostgreSQL) and 18 (SQLite): the typed-argument index takes the three types. No stored row changes, and the store's own API is unchanged.

- **Integers index as numbers.** `cell_args.type` takes `integer`. An integer's sort key (both backends), and its exact `num` on PostgreSQL, are a number's, so a range over an integer argument compares numerically and `cell_args_num` covers it. `datumesh_sort_item` and `slices::sort_item` treat `integer` as `number`.
- **Years and months as text.** `year` and `month` are text in the index and sort as strings, as dates do.
- **Migrations per backend.** PostgreSQL 22 replaces the two CHECKs of `cell_args`, rebuilds `cell_args_num` over both numeric types and replaces the sort and index functions. SQLite 18 rebuilds `cell_args` (SQLite cannot alter a CHECK) with its triggers and index put back as they were. A store at 0.8.0 requires migration 22 / 18 (0.7.4's freshness walk keeps 21 / 17, applied first).

## 0.7.4

Patch: the freshness walk (CONTRACT-freshness-walk; ruling 17 of 5 Dec). Additive, with migrations 21 (PostgreSQL) and 17 (SQLite), which add three tables (`computed_checks`, `function_marks`, `binding_records`; the last two are filled from the rows already held) and change no existing row. A store at 0.7.4 requires migration 21 / 17 before the new calls; the calls of 0.7.3 are unchanged.

- **A lineage check per computed version.** `computed_checks` holds, for each computed version, what its answer read (stored functions, resolved names and their function hashes, publishing hosts, the direct inputs' licences, each as a set) and the order number and instant it was born and last found fresh. A held read then needs two statements (the version with its check, and the lineage's high-water) instead of a walk of its inputs.
- **New `Store` methods** (defaulted to `Error::Unsupported`; both stores implement them):
  - `put_computed_checked`: a computed version and its check, together.
  - `put_check_if_absent`: the check of an existing version that has none (made before migration 21, or by `put_computed`), in one `INSERT ... ON CONFLICT DO NOTHING`; an existing check is left as it is. The engine writes it once, on the first current read that finds such a version fresh. The header of migration 21 says no row is made on a read; this method, added after it, is the one exception.
  - `held_check`: the computed version answering a cell as of an instant, with its check, in one statement.
  - `high_water`: the high-water of a lineage, current or as of an instant, in one statement.
  - `record_checked`: moves the check of a version found fresh again.
  - `seq_horizon`: an order number below which every version is committed.
- **New types.** `Lineage`, `CheckRow`, `HighWater`.
- **Public API.** Additions only, in `public-api.txt`.

## 0.7.3

Patch: the change marker (CONTRACT-patch-0.6.1 item 6; decided 28 Nov, with its second and third rounds). Additive, with migrations 20 (PostgreSQL) and 16 (SQLite), which add one table and triggers and change no stored row. A store at 0.7.3 requires migration 20 / 16 before the marker call; the calls of 0.7.2 are unchanged.

- **A change marker.** `Store::change_marker() -> Result<ChangeMarker>` reads two counters, kept by triggers in the database (on PostgreSQL two sequences, so no writer waits on another; on SQLite one row): `catalogue` moves on any write to `catalog_entries`, `descriptors`, `listings`, `listed_hosts`, the name and class bindings and `key_values`; `writes` moves on any receipt, cell, version or computed version written. A cell, receipt or version write leaves `catalogue` as it is. Reads move neither. Writes by any connection or process of the database move them, since the triggers are in the database. A caller compares a marker with the one of its last run and works only when it moved.
- **Triggers after the statement.** The marker's triggers are `AFTER ... FOR EACH STATEMENT` on PostgreSQL, so a statement that wrote nothing moves nothing. `key_values` moves `catalogue` only when a dictionary column changes (`owner`, `key`, `value`, `label`, `aliases`): `n_cells`, which `refresh_value_counts` sets, is derived and moves neither counter.
- **Writers in flight (PostgreSQL).** A sequence moves at `nextval`, before its writer commits. Two new `Store` methods let a caller work again once such a writer has ended:
  - `writers_in_flight() -> Result<Option<u64>>`, read right after `change_marker`: `None` when no transaction of this database that wrote is open, else a horizon. On SQLite always `None`.
  - `writers_finished(h: u64) -> Result<bool>`: whether every writer of this database in flight at the horizon `h` has ended. On SQLite always `true`.
  A writer is a transaction of the database that holds a granted `transactionid` lock (the snapshot's list alone misses the newest writer). Writers of other databases of the cluster do not count.
- **New type.** `ChangeMarker { catalogue: u64, writes: u64 }` (`Clone`, `Copy`, `Debug`, `PartialEq`, `Eq`, `Default`).
- **New `Store` methods** (defaulted to `Error::Unsupported`; both stores implement them): `change_marker`, `writers_in_flight` and `writers_finished`.
- **Public API.** Additions only: the type and the three methods, in `public-api.txt`.

## 0.7.2

Patch: the listing re-review's N1 (REVIEW-listing-060.md, "Re-review"; decided 27 Nov). Additive, with migrations 19 (PostgreSQL) and 15 (SQLite), which change no existing row. A store at 0.7.2 requires migration 19 / 15 before the clock calls; the listing calls of 0.7.0 are unchanged.

- **A listed name's own clock.** `listings.unreached_since` (nullable, an instant) is the instant a listed name was first not reached by a run that read its host's catalogue. `NULL` while it is reached. The column is not part of `Listing`; `put_listing` leaves it alone (a changed listing keeps its clock, the run decides), and `delete_listing` takes it with the row.
- **New `Store` methods** (defaulted to `Error::Unsupported`; both stores implement them):
  - `set_listing_unreached(name, since: Option<&str>) -> Result<bool>` sets or clears the clock. `Error::NotFound` with no listing of `name`, `Error::Invalid` when `since` is not an instant. When the stored value already equals `since` nothing is written and the answer is `Ok(false)`; otherwise `Ok(true)`. No other column is touched (not `fetched_at`).
  - `listing_unreached(name) -> Result<Option<String>>` returns the clock, `None` when it is reached or there is no listing.
- **Public API.** Additions only: the two methods, in `public-api.txt`.

## 0.7.1

Patch: the listing review round (REVIEW-listing-060.md, C3; decided 27 Nov). No API change.

- **A listing never takes another source's entry.** `put_listing` over a catalogue entry of source `publisher` or
  `operator` with the same name returns `Error::Invalid` ("a catalogue entry of another source has this name") and
  writes nothing: the entry, the listing rows and the descriptors are as they were. A listing still replaces its own
  entry. So `delete_listing` can no longer remove another source's entry.
- **Descriptors stay append-only.** A dropped listing's descriptor stays in `descriptors`, as every descriptor does.

## 0.7.0

Additive, with migrations 18 (PostgreSQL) and 14 (SQLite), which change no stored row (CONTRACT-http-listing L3). A store on an older schema writes as 0.6.5 did, until migrated; a store at 0.7.0 requires migration 18 / 14 before the listing calls.

- **Listings.** A listing is a function of another mesh's namespace, kept as a description only: its name, function hash, descriptor bytes, the subjects (the four keys of a catalogue subject) its host's catalogue puts it in, its key id, label, description, and the instants it was fetched and first listed. A listing is not a binding: `name_bindings`, the namespace checks, `cells`, `receipts` and `versions` are never touched, and the name does not resolve here.
- **New types.** `SubjectKeys` (domain, thing, measure, region; ordered in that order), `Listing`, `ListingWrite` (`Unchanged`, `Inserted`, `Changed`), `ListedHost` (the host, the day last seen, the instant first unreachable), and the constant `LISTING_SUBJECTS_MAX` (256).
- **New `Store` methods** (defaulted to `Error::Unsupported`, both stores implement them): `put_listing`, `listing`, `listings_of`, `listing_count`, `delete_listing`, `put_listed_host`, `listed_host`, `listed_hosts`, `delete_listed_host`. `put_listing` checks the listing first (the host is a DNS name, the name is under it, the descriptor hashes to `fn_hash`, the subjects are 1 to 256, ascending and unique, the keys are names of at most 32 bytes, the instants are instants), and writes nothing unless the row changes in a field other than `fetched_at` and `listed_at`; a change keeps the stored `listed_at`.
- **Catalogue.** `CatalogSource::Listed` (`listed`, with `signed_by` = the host) is the source of a listed name's catalogue entry, written with its listing and removed with it. Its facets are the subjects' distinct values, at most 8 per key. `catalog_entries.source` takes `listed`: PostgreSQL drops and re-adds its CHECK; SQLite rebuilds the table, keeping every row, id and `updated_at`.
- **Tables.** `listings` (one row per name, no history; the descriptor is also in `descriptors`) and `listed_hosts` (one row per host; `last_seen` a day, `unreachable_since` an instant, both empty when unset). Migrations change no existing row.
- **Behaviour.** `delete_listing` removes the name's row and its catalogue entry; `delete_listed_host` removes the host's row and every listing of the host. The descriptor stays in `descriptors` (content-addressed).
- **Public API.** `CatalogSource` gains the variant `Listed`; `public-api.txt` shows the additions only.

## 0.6.5

Additive, with migrations 16 and 17 (PostgreSQL) and 12 and 13 (SQLite). A store on an older schema writes as 0.6.4 did, until migrated; a store at 0.6.5 requires migration 17 / 13 before reads.

- **Member sets.** `member_sets`: one row per slice read (the slice's canonical bytes, the member count, the latest member tx, the as-of, the members' distinct licences as JCS text, and `seen_seq`). `Store::put_member_set` (insert or nothing), `Store::member_set`, and `MemberSet::from_manifest`.
- **The recorded time.** `Version::recorded`, set by the store at insert: the greater of the signed tx and the store's recording clock (`PoolOptions::recording_clock`, `SqliteOptions::recording_clock`), the signed tx with no clock. Every as-of read selects by it. `Store::recording_time(signed_tx)` gives what the next put records. The recorded time is assigned under the version lock (PostgreSQL `pg_advisory_xact_lock(7412030007)`; SQLite `BEGIN IMMEDIATE`), so it follows commit order. `Store::barrier()` waits for writers in flight.
- **Insertion sequence.** `Version::seq`, assigned at insert, only increasing, never updated (withdrawals included). `Store::slice_seq(slice)` is the highest seq among the versions of the slice's cells, 0 when none; `Store::fn_seq(fn_hash)` the highest for a function, in one probe.
- **Slice definitions.** `slice_definitions`, kept once per slice: `Store::put_slice_definition`, `Store::slice_definition`.
- **Reads for the engine.** `Store::slice_member_hashes(slice, asof, limit)` and `Store::next_version_after(cell_id, recorded)`.
- **Re-runs.** A version again at the same (cell, tx) with the same receipt is a no-op; another receipt at that (cell, tx) is refused with `NotLater`.
- **Store-side migration rules.** On PostgreSQL, one `UPDATE` of `versions` sets `recorded` and `seq` for existing rows (in physical order); on SQLite, a raw insert with no `seq` gets one from a trigger, which updates `function_seqs`.
- Trait additions are defaulted (the trait is sealed).
- **Behaviour changes.** `put_version` and `put_cells` of the same receipt at an existing (cell, tx) now return `Ok` and write nothing; 0.6.4 returned `NotLater`.
- **Second review (27 Nov).** `Store::later_bound(cell_id, recorded)`, the least start of `max(receipt asof, recorded)` over the versions recorded later (one aggregate row). `Store::slice_member_hashes` and `slice_member_hashes_within(slice, asof, limit, timeout)` list the members' receipt hashes in no particular order, without withdrawals, under a statement timeout (PostgreSQL) or an interrupt timer (SQLite). The barrier is one statement on PostgreSQL under `PoolOptions::barrier_timeout` (default 5 s; `SqliteOptions::barrier_timeout` bounds its wait on SQLite); a barrier, a timed listing or a lock wait that runs out returns `Error::Timeout`. A version's recorded time is also a microsecond after its cell's latest, so versions of one cell, even in one batch, never share one. `put_cells` looks up its existing versions in one statement.

## 0.6.4

Additive (CONTRACT-0.5.1 S1 to S3; migrations 15 (PostgreSQL) and 11 (SQLite)). A page of a slice in key order, and the bindings of a class by its hash.

- **A stored sort key per cell.** `cells.sort_key` (bytea on PostgreSQL, BLOB on SQLite, never NULL: empty for a cell with no arguments) is the cell's arguments in ascending name order, each as its type's name and then its value, encoded so that the bytes compare as the slice order does: a number by value (a sign byte, then the exponent, the digits and a terminator; a negative's bytes complemented), any other type by its bytes, with a shorter prefix first. The order is the one `slice_values` gives. `SliceValue` gains the public field `sort_key: Vec<u8>` (`SliceValue` is `#[non_exhaustive]`); `slice_values` and the other value readers fill it.
- **`Store::slice_page(slice, asof, after, limit)`**: the members whose sort key is after `after` (exclusive; all when `None`), in key order, at most `limit`, with the membership of `slice_values` (a withdrawn or not-yet-present member is left out and does not count against `limit`). A walk of pages, each from the last member's key, gives `slice_values` member for member. A version slice has no key order: `Error::Unsupported`. The trait method has a default (built on `slice_values`); both stores read the index `cells (fn_hash, ns, fn, sort_key)`.
- **How a page is read (PostgreSQL).** When the slice's leading fixed arguments (in name order), and a range on the next argument, form a key prefix, a page reads that key range: O(limit) rows. When they do not (a fixed argument after an open one), the candidates come from the most selective bound argument's index and are ordered by key: O(members of the slice). With no bound argument, the index is walked from its start: O(limit). Key ranges and walks run with bitmap scans off for that read, because the planner takes a bytea range for a few rows and would otherwise sort every member.
- **Class bindings by hash.** Index `class_bindings (class_hash, class_name, tx)`.
- **Migrations.** PostgreSQL 15: the cells-insert trigger (still counting cells per function, as migration 12) computes the key; the rows already there are filled in SQL. SQLite 11: a trigger on `cell_args` refreshes the cell's key after each argument; the rows already there are filled in SQL. On SQLite, `cells` keeps its append-only guard for its identity columns; the key column alone may be filled, once per row, by these migrations and their trigger.
- The SQLite connections register the scalar function `datumesh_sort_item(type, value)` (the key's part of one argument), which the trigger uses.

## 0.6.3

The content of 0.6.0. 0.6.2's tag stopped on the CI step that imports the whole vector directory (receipt/relayed-full beside stored-number again); the step now leaves relayed-full out. Earlier: 0.6.0's tag stopped on a conformance test recomputing the new withdrawal vector of spec-0.7.0 (the test now skips withdrawals); 0.6.1's on the TLS command test importing receipt/relayed-full beside stored-number (one cell, one tx) and on two items unused without the `sqlite` feature. The tags v0.6.0, v0.6.1 and v0.6.2 stay where they are.

## 0.6.2 (tagged, not published)

## 0.6.1 (tagged, not published)

## 0.6.0 (tagged, not published)

**BREAKING** (CONTRACT-classes-round K5; spec 16.2, 16.3, 16.6). `Store::bind_class` binds a method name under the class only for the methods that class adds or overrides: those whose function hash its parent's flattened descriptor does not give, or that the parent does not have. Under 0.5.3 (released) it bound every flattened method, inherited ones included, so `S/m` of an inherited method answered the parent's function. Now that name is not bound: a plain read of `S/m` of an inherited method is `E_NAME_UNBOUND` (or `E_FORMULA_UNRESOLVED` in a body), and the object form `N(k).m` reaches it through the defining class. An overridden method is still bound under `S`. The parent's names are unchanged, and a class with no parent binds every method as before. No stored value and no table changes: a name bound under 0.5.3 stays bound at its tx, so the inherited names bound by an earlier binding of a subclass remain bound; a rebind under 0.6.0 binds only the subclass's own methods and does not unbind them. `datumesh-store-cli` 0.6.0 follows the store version and pins it exactly.

### Withdrawals and closed names (also in 0.6.0)

Additive (CONTRACT-round-0.7 R1 and R2; spec 8.1 `spec-0.7.0`, and the names of 9.6). `Version` gains the public field `withdrawn: bool` (`Version` is `#[non_exhaustive]`); `Store::close_binding(name, at)` is new, with a default `Error::Unsupported`, implemented by both stores. Nothing is removed and no existing signature changes. Migrations 14 (PostgreSQL) and 10 (SQLite): the receipts of a withdrawal store `value_type` and `value` as the empty text (no valued receipt has an empty type), and the two binding tables take a NULL hash (SQLite rebuilds them, with their triggers and index as they were).

- A withdrawal is a version of its cell with no value. `put_receipt`, `put_cells` and `put_version` accept withdrawal bytes (verified like any stored receipt; a tampered or invalid one is `Error::Invalid`, never a panic), and `Resolver::receipt` returns their canonical bytes. `Receipt::from_json` refuses them, as the core does.
- `stored_asof`, `version_asof`, `versions`, `versions_limit`, `latest` and `latest_many` return the withdrawal as a `Version` with `withdrawn == true` (the late-signed rule of `stored_asof` is unchanged). `versions_between` lists it too.
- `Resolver::evaluate` is `None` while the answering version is a withdrawal. `slice_values`, `slice_values_limit` and `slice_values_page` leave withdrawn cells out, and `slice_members` leaves them out as well; `stored_receipts_of` lists the valued receipts only.
- `cell_count` and `stored_cell_count` do not change on a withdrawal of an existing cell.
- `put_computed` refuses a withdrawal (`E_SCHEMA`): a computed version states a value.
- `Store::close_binding(name, at)` closes the latest binding of a function or class name from `at` on: `resolve_name`, `resolve_binding`, `resolve_class` and `resolve_class_binding` give `None` from `at`, and the old binding before it. A class name's close also closes its method names (`<class>/<m>`, those its binding bound and that are still bound) from the same `at`. A closed name may be bound again later (a `tx` after the close). Each close is one row of the binding history (`written_at` filled). A name with no binding, or whose latest binding is closed, is `Error::NotFound` (`what` `binding`); `at` not later than the name's latest binding is `Error::NotLater`; a malformed instant is `E_CANON_INSTANT`.

### `slice_withdrawn_latest` (also in 0.6.0)

Additive (SPEC 8.2, spec-0.7.0). `Store::slice_withdrawn_latest(slice, asof)` gives the `(tx, asof)` of the greatest withdrawal among the cells that match the slice whose version answering as of `asof` (the rule of `stored_asof`) is a withdrawal, or `None`. One indexed query on each backend; a version slice's one cell is read with `stored_asof`. The default is `Error::Unsupported`; both stores implement it. No table changes.

### Catalogue `source_name` and bounded `extensions_of` (also in 0.6.0)

Additive (CONTRACT-round-0.7 R8 and R11). `CatalogEntryExt` and `FacetedEntry` gain the public field `source_name: Option<String>` (`CatalogEntryExt::new` gives `None`); `upsert_catalog_ext` stores it, `catalog_entry_ext` and `catalog_entries_with_facets` read it back, a republish with `None` clears it, and the 0.5.2 `upsert_catalog` leaves it of an existing row. `Store::extensions_of_limit(class, limit)` is the first `limit` of `extensions_of(class)`, read with a SQL `LIMIT` on both backends (default: truncate). Migrations 14 (PostgreSQL) and 10 (SQLite) add the nullable column `catalog_entries.source_name` and, on PostgreSQL, a partial index on `(extends, name) WHERE extends IS NOT NULL`.

### Catalogue facets and `extends` (also in 0.6.0)

Additive: catalogue facets and `extends` (CONTRACT-classes-round C2 and K9; spec 16.8 and 9.6). Five methods on `Store` (`upsert_catalog_ext`, `catalog_entry_ext`, `catalog_entries_with_facets`, `extensions_of`, `class_names_bound_to`), four types (`CatalogEntryExt`, `FacetedEntry`, `Facets`, and the `CatalogEntryExt::new` constructor); nothing is removed and no existing method or `CatalogEntry` field changes. `upsert_catalog` leaves the facets and `extends` of an existing row as they are. Migrations 13 (PostgreSQL) and 9 (SQLite), after the released 0.5.3 counters (12 and 8), add the columns `facets` (JSON text, `'{}'` by default, a JSON object) and `extends` (NULL by default) to `catalog_entries`; no stored value changes. 
### Added

- `Store::upsert_catalog_ext(&[CatalogEntryExt])`: inserts or replaces entries with their facets and `extends`, all or nothing. The store refuses a facet key other than `domain`, `thing`, `measure`, `region` or `frequency`, a facet of 0 or more than 8 names, a name that is not a name (2.2) or is longer than 32 bytes, names not ascending and unique, and an `extends` that is not a full name or is on an entry that is not a function (`Error::Invalid`).
- `Store::catalog_entry_ext(kind, name)`: an entry with its facets and `extends`.
- `Store::catalog_entries_with_facets()`: the entries that have a facet, by kind then name, each with its first binding time (`FacetedEntry::first_bound`, `None` when never bound).
- `Store::extensions_of(class)`: the functions whose `extends` is `class`, by name.
- `Store::class_names_bound_to(class_hash, at)`: the class names whose class binding as of `at` is `class_hash`, in byte order (a name rebound away is no longer listed from that binding's `tx`; function names are never listed; none bound is an empty list).
- Each new method has a default in the trait (`Error::Unsupported`), so an `impl Store` that delegates only the 0.5.2 methods still compiles.

The store does not check that `extends` names a stored class, nor the key rule of 16.3: http does that when it publishes.
## 0.5.3

Additive, and the reads that were counts over whole tables are now counters and bounded queries (CONTRACT-round-0.7-P, Store 0.5.3, SP1-SP7). Eight methods; nothing is removed, and no existing signature changes. Migrations 12 (PostgreSQL) and 8 (SQLite) add two counter tables and a trigram index; the migrations fill the counters from the rows already stored, once.

### Added

- `Store::cell_count(ns, fn_name, fn_hash)`: the cells of a function name and hash, read from the counter `cell_counts` (by primary key). `stored_cell_count` and the catalogue summary's `n_cells` read the same counter, not a count over `cells`. A new cell adds one (by the statement trigger on PostgreSQL, by a trigger on SQLite); a second version of a cell adds nothing.
- `Store::function_test(fn_hash, case)`: one test by primary key.
- `Store::function_tests_failing(fn_hash, fn_name, limit)`: up to `limit` failing or erroring tests, by case, with a SQL `LIMIT`.
- `Store::false_test_cells(fn_hash, limit)`: the stored `test_case` cells whose latest version is `false` and whose `function_hash` argument is the given hash, with the bytes of that version's receipt, in one query.
- `Store::dependants_of(name, at, limit)`: the names bound at `at` to a function that reads `name`, in one query.
- `Store::slice_values_page(slice, asof, after_cell_id, limit)`: a page of a slice's values by cell id.
- `Store::catalog_entries_all(limit)`: the catalogue's (kind, name, label, description), without counts.
- `Store::dictionary_values_ordered(owner, key, limit)`: a dictionary's values in insertion order.

### Changed

- The function test counter `function_test_counts (fn_hash, fn_name, n, pass, fail, error, not_run, last_run_at, branches_total, branches_covered)` (`fn_name` `''` for an unnamed test) is kept in the transaction of each write to a test. `function_test_summary` reads it. Branch counts are kept per hash on the counter and are no longer written to every test row; `function_tests` and `function_test` read them from the counter.
- `text_find` ranks in SQL (`ORDER BY` the score, then the name) and applies its limit there: it no longer loads every match. Scores are integers in tens (10, 8, 5 per word, then the mean), so the order is exact and the same as before. PostgreSQL adds a trigram index on `lower(catalog_entries.name)`; the search's scoring functions are in the migration (`datumesh_word_score`, `datumesh_entry_total`, `datumesh_value_total`), and SQLite registers the same as connection functions.
- `set_function_branches` on a function with no tests is still a no-op.

## 0.5.2 (unreleased)

Additive: the function names of tests, bounded reads, exact dictionary and catalogue lookups (CONTRACT-0.4.9, Store 0.5.2, S1-S8). Fourteen methods, one type (`TestSummary`); nothing is removed and no existing method changes. Migrations 11 (PostgreSQL) and 7 (SQLite) add a column, an index and a table; no stored value changes, and a store of 0.5.1 keeps its function tests unnamed.

### Added

- `function_tests.fn_name` (NULL until named) with an index on `(fn_hash, fn_name, case)`, and table `open_keys (owner, key, marked_at)`.
- `Store::name_function_tests(fn_hash, names)`: names the tests of the given cases; a name once set is never changed. Returns the rows changed.
- `Store::unnamed_function_tests(limit)`: up to `limit` unnamed tests, by (fn_hash, case).
- `Store::function_test_summary(fn_hash, fn_name)`: the counts (`pass`, `fail`, `error`, `not_run`), the latest run and the branch counts, in one aggregate; `fn_name` `None` is every test of the hash. `TestSummary` (non-exhaustive, `Default`) is exported at the root.
- `Store::function_tests_page(fn_hash, fn_name, after_case, limit)`: a page of tests by case, with a SQL `LIMIT`.
- `Store::stored_receipts_of(ns, fn_name, fn_hash, limit)`: the receipts of the latest stored version of up to `limit` cells of a function, lowest cell id first.
- `Store::slice_values_limit(slice, asof, limit)` and `Store::versions_limit(cell_id, from, to, limit)`: the first `limit` members of `slice_values` and `versions`, in the same order, with the `LIMIT` in SQL.
- `Store::stored_cell_count(ns, fn_name, fn_hash)`: the cells of a function name and hash that have a stored version.
- `Store::has_key_value(owner, key, value)`, `Store::key_value_count(owner, key)`: exact dictionary lookups.
- `Store::open_key_count()`: the number of keys marked open, of any owner.
- `Store::mark_key_open(owner, key)` and `Store::key_is_open(owner, key)`: an open key takes no automatic values (rule H7 of the mesh).
- `Store::catalog_entry(name)`: the catalogue entry of an exact name (a function's before a method's before a class's).

Every new method has a default in the trait, so an `impl Store` that delegates only the 0.5.1 methods still compiles. The defaults answer from the 0.5.1 methods where they can (`slice_values_limit`, `versions_limit`, `function_test_summary` and `function_tests_page` without a name, and `has_key_value` through `text_find`), and are `Error::Unsupported` otherwise.

## 0.5.1

Additive, and one fix: function tests, the index of descriptor inputs and the names bound to a function (Build 2, Part 3, calculus). Six methods and one type; nothing is removed. `public-api.txt` gains them (`tools/public_api.sh`). Migrations 10 (PostgreSQL) and 6 (SQLite) add a table, two indexes and the descriptor-inputs table; the migrations also back-fill the inputs index from the descriptors already stored. No existing table or stored value changes.

### Added

- Table `function_tests`: one row per (function hash, case), with the canonical test line, the signer, the last run (instant, result, detail) and the branch counts of the function. Append-friendly: no trigger.
- Table `descriptor_inputs`: one row per fully qualified name in a descriptor's `inputs`, with an index on the name. `put_descriptor` writes it in the descriptor's transaction (both backends; a descriptor with no inputs indexes nothing). The migrations back-fill it from the descriptors stored before 0.5.1, from their JSON. An index on `name_bindings (fn_hash, fn_name)` serves `bound_names`.
- `FunctionTest` (at the root, non-exhaustive) with `FunctionTest::new(fn_hash, case, test_json, signed_by)`.
- `Store::put_function_test(test)`: inserts a test, once per (fn_hash, case). `Ok(true)` when inserted; `Ok(false)` and no change when the row exists (the first writer's signer and test line stay).
- `Store::function_tests(fn_hash)`: the tests of a function, ordered by case.
- `Store::record_function_test(fn_hash, case, run_at, result, detail)`: sets the last run of an existing test. `Ok(false)` when there is no such test. `result` is `pass`, `fail` or `error`; any other value is `Error::Invalid`.
- `Store::set_function_branches(fn_hash, total, covered)`: sets the branch counts on every test of the function (a no-op when there are none). `covered` above `total` is `Error::Invalid`.
- `Store::function_readers(name)`: the function hashes of the stored descriptors whose `inputs` contain `name`, distinct, ascending.
- `Store::bound_names(fn_hash)`: every name ever bound to the hash, distinct, ascending. A name since bound to another hash still lists this one.

### Fixed

- Dropping a `PgStore` on a thread that is inside a tokio runtime (an async task, a `block_on`) panicked: the sync client runs a runtime of its own, which cannot be dropped there. The pool now closes its connections on a detached thread, which nothing joins; a connection the pool discards is closed the same way.

## 0.5.0

Additive: the catalogue (Build 2, Part 2, R1). Ten methods, and the types they take and return; nothing is removed. `public-api.txt` gains them (`tools/public_api.sh`). Migrations 9 (PostgreSQL) and 5 (SQLite) add tables; no existing table or stored value changes.

### Added

- Tables (`CONTRACT-build2-part2-read` R1). `catalog_entries`: one row per (kind, name), with label, description, arguments, examples, source (publisher or operator) and signer. `key_values`: the dictionary of a key of an owner, with a label, aliases (the publisher's) and `n_cells`. `find_misses`: query text and time, no other column. On PostgreSQL, `embeddings` (model, ref kind, ref id, `vector(384)`, an HNSW index on cosine distance), made only where the `vector` extension is available (`pg_available_extensions`), with `CREATE EXTENSION IF NOT EXISTS vector`. Trigram indexes (`pg_trgm`) where that extension is available. SQLite has the same tables without vectors.
- `Store::upsert_catalog(entries)`: insert or replace by (kind, name), all or nothing, with the bounds checked first (names by the core's rules, a label of at most 120 bytes, a description of 1 to 1024 bytes). An operator's entry never replaces a publisher's. Returns the ids.
- `Store::upsert_key_values(owner, key, values)`: adds and replaces values (label and aliases); does not prune, and keeps `n_cells`. Returns the ids.
- `Store::refresh_value_counts()`: sets each value's `n_cells` to the number of cells of the owner's function with that value for the key.
- `Store::text_find(query, limit)`: entries and values matching every word of the query, case-insensitively and literally (`%`, `_` and `\` are characters). A word scores 1.0 as a whole field, 0.8 as a word of a field, 0.5 inside a field; the score is the mean over the words, so it lies in (0, 1]. Best first, ties by name.
- `Store::vector_find(model, vec, limit)` and `Store::put_embeddings(model, items)`: cosine search over the embeddings of one model (score = 1 minus the cosine distance) and storage of them, on PostgreSQL with the `vector` extension. A vector has 384 finite values, not all zero. A reference to an entry or value that is not stored is refused. Changing an entry's text or a value's label drops its embedding.
- `Store::pending_embeddings(model, limit)`: the entries and values with no embedding for the model, with the text to embed.
- `Store::vector_available()`: whether the `embeddings` table exists, looked at when the store is opened.
- `Store::log_miss(query)`: records a search that found nothing (trimmed, at most 512 bytes on a character boundary; a blank query records nothing). The newest `FIND_MISSES_CAP` (100,000) rows are kept.
- `Store::catalog_summary()`: every entry with its label and cell count, and every dictionary with its number of values and its first 50 by value.
- `Error::Unsupported`: a vector call where `vector_available()` is false (SQLite, or PostgreSQL without the extension).
- Types at the root: `CatalogEntry`, `CatalogKind`, `CatalogSource`, `KeyValue`, `EmbedRef`, `Embedding`, `PendingEmbedding`, `Hit` (non-exhaustive), `Summary`, `SummaryEntry`, `Dictionary`, `DictionaryValue`, and `FIND_MISSES_CAP`.

## 0.4.3

Additive: three methods and one type; nothing is removed. `public-api.txt` gains them (`tools/public_api.sh`). No change to any receipt, hash or stored value: the same rows as calling `put_receipt` and `put_version` one by one.

### Added

- `Store::latest_many(cell_ids)`: `latest` of each id, one entry per input in input order (duplicates allowed; empty input, empty result). The first malformed id is the error, as `latest` gives it. PostgreSQL answers up to 10,000 ids per statement.
- `Store::receipts_many(hashes)`: `receipt` of each hash, in input order, as owned bytes (`None` for a missing or malformed hash). PostgreSQL: one statement per 10,000 hashes.
- `Store::put_cells(items)` with `CellWrite` (exported at the root): for each item in order, `put_receipt` of its receipt and, when it has a version, `put_version` of that cell, tx and the receipt's hash. Returns the receipt hashes in order, and every check and error is the one of those two calls, for the first item that fails.
  - PostgreSQL: one transaction, all or nothing. The round trips do not grow with the items in the normal case (the stored receipts of the call with one `= ANY`, the key documents of the signer hosts, the version locks in one statement in item order, the latest tx of the cells, then one multi-row insert each for receipts and versions; edges only for receipts with inputs). Signatures are verified on up to `available_parallelism()` threads. Calls of up to 10,000 items are the size it is written for.
  - SQLite: the default method, which loops over `put_receipt` and `put_version` and stops at the first error. It is not atomic: the items before a failing one stay stored, as they would after the same loop.

### Changed

- The slice statements (members, values, changed-since and computed cells) check each value-bound argument with an index-only probe of `cell_args_value`, and a driven slice's candidates are a materialized CTE joined to `cells` by primary key (PostgreSQL). The rows are the same; no schema change and no new index. SQLite is unchanged.
- PostgreSQL migration 8 (`0008_index_cell_per_statement.sql`): the cell index of a stored receipt runs once per statement, not once per receipt. It makes the same `cells` and `cell_args` rows; no backfill, no change to any stored value. SQLite is unchanged.

## 0.4.2

Additive: the trait is sealed, and the new methods are required, with no default. `public-api.txt` gains 8 additions and no removals (`tools/public_api.sh`).

### Added

- `Store::computed_cells(slice, asof, limit)`, on both backends: the cells matching a slice (as
  `slice_values` matches them: the fixed arguments, `fn_hash`, `ns`, `fn` and the number of
  arguments) that have a computed version answering as of `asof` (`tx <= asof` and the receipt's
  asof `<= asof`, as `computed_asof` answers). Ascending by cell id, at most `limit` (`slice_values`
  takes no limit, so this one does; a `limit` of 0 gives none), each `Cell` with its arguments from
  the typed-argument index. A cell with only a stored version is not returned.
- `Store::has_bindings_under(namespace)`: whether any name binding or class binding has a name
  starting with `namespace` and `/` (`"a.example/n"` is not a namespace of `a.example/ns/f`).
- Migrations: PostgreSQL 0007 (`binding_audit`) and SQLite 0004 (`binding_audit`): the audit
  column `written_at` on `name_bindings` and `class_bindings`. The database fills it at insert
  (PostgreSQL `DEFAULT now()`, SQLite the insert statement's `strftime('%Y-%m-%dT%H:%M:%fZ','now')`).
  Rows written before the migration are `NULL`. It is in no hash and read by no API. The
  append-only triggers are unchanged. Declarations are key-document bytes in `namespaces`, not
  rows, so they get no column.

## 0.4.1 (unreleased; branch step-1.5-namespace-validation, held for the spec-0.5.0 round)

Additive: cargo-semver-checks 0.51.0 against 0.4.0 finds no semver update required (SEMVER_RESULT). `datumesh-store-cli` 0.4.1 follows the store version; its changes are the export and import of classes below.

Classes (SPEC 16.1 to 16.3, 9.7): a class descriptor is stored by its class hash, and a class
name is bound over transaction time to a class, with its methods bound in the same transaction.
The store records what it is given. The owner rule (16.2 step 1) is the definer's check, not the
store's: http and the engine enforce it. Requires `datumesh-core` 0.3.8 (not yet published; the
lock is updated at release).

Domain validation (step 1.5): the store records the outcome of each check of a host's key
document, suspends a namespace after consecutive failures and refuses new writes under a
suspended one. Additions only (the trait is sealed; `Namespace` and `Error` are
non-exhaustive); new migrations, none edited.

### Added

- Migrations: PostgreSQL 0005 and SQLite 0002 (`namespace_checks`): `namespaces.consecutive_failures`
  (not null, default 0) and `namespaces.last_checked_at` (PostgreSQL also `last_checked_at_at`).
- `Namespace::consecutive_failures` and `Namespace::last_checked_at`.
- `Store::record_namespace_failure(host, checked_at, threshold)`: counts the failure and
  suspends (`suspended_at`, the single record of suspension) when the count reaches the
  threshold; `Store::record_namespace_success(host, checked_at)`: resets the count and
  reinstates; `Store::namespaces()`: every namespace, by host.
- `Error::NamespaceSuspended { host, suspended_at }`: new writes under a suspended namespace
  (`put_receipt` of a receipt signed by the host, `put_version` of such a receipt,
  `bind_name` of a name under the host) are refused with it. Reads, verification, putting a
  receipt that is already stored, and `put_namespace` (a rotation) are not affected.

- Migrations: PostgreSQL 0006 and SQLite 0003 (`classes`): `classes` (the canonical flattened
  class descriptors by class hash; PostgreSQL also checks the hash against the bytes) and
  `class_bindings` (a class name over tx), append-only and in tx order as the other tables. On
  PostgreSQL triggers keep the one namespace of names. Existing rows are untouched.
- `Store::put_class(bytes)`: stores a flattened class descriptor under its class hash and returns
  the hash. The core checks it (`ClassDescriptor::from_json`). The bytes must be the canonical
  form: other bytes are refused with `E_SCHEMA` and nothing is stored. Idempotent. Refused with
  `Error::NamespaceSuspended` while the steward's namespace is suspended, even for a class
  already stored. The store does not check the owner (16.2 step 1; see above).
- `Store::class(class_hash)`: the canonical bytes of a stored class, `None` when not stored.
  Never refused under a suspended namespace.
- `Store::bind_class(class_name, class_hash, tx)`: binds the class name, and each method
  `<class name>/<m>` of the flattened descriptor to its function hash, in one transaction. The
  class and every method descriptor must be stored (`NotFound`, `what` `"class"` or
  `"descriptor"`); `tx` must be later than the latest binding of each name (`NotLater`). On any
  failure nothing is bound. Refused with `NamespaceSuspended` while the host of the class name is
  suspended.
- `Store::resolve_class(class_name, asof)` and `Store::resolve_class_binding(class_name, asof)`
  (with `ClassBinding { class_hash, tx }`, as `resolve_binding` gives `Binding`): the class
  name's binding as of `asof`.
- `Error::NameTaken { name, bound_as }`: class names and function names are one namespace.
  `bind_class` of a name bound as a function, and `bind_name` of a name bound as a class, are
  refused with it; so is a method name bound as a class. A method name bound as a function is
  bound again.
- `datumesh-store-cli`: `export` writes the classes (`{"class":…}`, after the descriptors) and
  the class bindings (`{"class_binding":…}`); `import` reads them back. A store with no class
  bindings exports exactly what 0.4.0 did; with them, the names and class bindings are in one
  tx-ordered list. No new commands.

## 0.4.0 (2026-11-02)

For the local resolver (step 1.8a): a second backend, SQLite, in one file with no server,
implementing the sealed `Store` with the same behaviour as `PgStore`. Additions only for
users of `PgStore` (`API-CHANGES-0.4.0.md`); 0.4.0 because the trait gains a backend.

### Added

- `SqliteStore` (`open`, `open_with`, `connect` for `sqlite:` URLs, `path`,
  `check_statements`) and `SqliteOptions` (`max_size`, `busy_timeout`, `durable`): every
  `Store` and `Resolver` method, every error code and rule of `PgStore`. SQLite is compiled
  in (`rusqlite` 0.40 with `bundled`), behind the feature `sqlite`, on by default
  (`default-features = false` builds the PostgreSQL store alone).
- `SqliteStore::open_existing` (no file is created; a missing path is `no such database
  file`) and `migrate::sqlite::check_file(path)`; `open` creates a missing file. The
  command's `migrate --check` on SQLite creates nothing.
- `migrate::sqlite::{MIGRATIONS, apply, catalog, check}` and `migrations/sqlite/0001_initial.sql`:
  the schema of PostgreSQL migrations 1-4 in one, with the differences listed in the README.
- Concurrency on one file from several threads and processes: WAL, a busy timeout,
  `BEGIN IMMEDIATE` for every write, triggers for the append-only and order rules (on any
  connection), a bounded write-ahead log.
- Exact decimals in SQLite's typed-argument index: a sortable text encoding (`sort_key`).
- `DatabaseError::code` gives SQLite's result code name (`SQLITE_BUSY`, ...) for SQLite.
- The command takes a SQLite file as `DATABASE_URL` (a path or a `sqlite:` URL): `migrate`
  (`--check` against a scratch database in memory), `import`, `export` (the same lines as
  PostgreSQL's for the same contents), `bench` (the same rows).
- Tests: one conformance suite runs every shared test against both backends (`pg::*`,
  `sqlite::*`); `tests/sqlite_processes.rs` (several processes and threads on one file).

### Changed

- `DatabaseError`'s source is the driver's error behind a `Box<dyn Error + Send + Sync>`
  (private; `source()` still returns it).
- `datumesh-store-cli` 0.4.0 depends on `datumesh-store = "=0.4.0"` and on `rusqlite`.

## 0.3.2 (2026-10-26)

For the engine 0.3.1: the members of a slice as values, and a cheap check that a slice does
not change after A. Additions only (`API-CHANGES-0.3.2.md`).

### Added

- `Store::slice_values(slice, asof) -> Result<Vec<SliceValue>>`: the members
  `slice_members` gives, in its order and by its answering rule, each as its version, its
  receipt's typed value and its cell (with its arguments), without receipt bytes.
- `SliceValue { version, value, cell }` (`#[non_exhaustive]`).
- `Store::slice_changed_after(slice, asof) -> Result<bool>`: whether a cell matching the
  slice (for a version slice, its cell with a `tx` in `[from, to]`) has a stored version whose
  receipt's asof is after A, with index scans only: two bounded probes choose between the
  function's receipts with an asof after A (new index `receipts (fn_hash, asof)`) and the
  slice's candidate cells (new index `receipts (cell_id, asof)`), and one query walks the
  smaller, stopping at the first match. `false` means the members and their versions answer the same as of
  every later time until such a version is stored; `true` can be conservative.
- Migration 4 (`0004_receipt_values.sql`): `receipts.value_type` and `receipts.value`
  (backfilled from the canonical bytes, checked equal to them, filled by a trigger when an
  insert does not name them, as `asof` is), and the indexes `receipts_fn_hash_asof`, `receipts_cell_asof`.
- The command: `bench` times `slice_values` and `slice_changed_after` on the shapes of
  `slice_members`.

### Changed

- `datumesh-store-cli` 0.3.2 depends on `datumesh-store = "=0.3.2"`.

## 0.3.1 (2026-10-25)

For the formula dialect (spec-0.4.0, slice-as-lineage): the members of a slice as of A,
version ranges, manifests, and receipts whose inputs cite slices. Additions only
(`API-CHANGES-0.3.1.md`); `Store` is sealed, so its new required methods break no
implementor.

### Added

- `Store::slice_members(slice, asof) -> Result<Vec<SliceMember>>`: the members of a
  `datumesh_core::Slice` as of A (SPEC 15.13): the cells of its function whose bound
  arguments are equal, ranged ones within the range in the type's order (numbers as exact
  decimals, dates and instants chronologically, strings by code point) and open ones any
  value, with the stored version answering as of A (`tx <= A` and the receipt's
  `asof <= A`, as `stored_asof`) and its receipt's bytes; in key order (open and ranged
  arguments by ascending name, each in its type's order). A version slice is
  `versions_between` of its cell. Found with a range scan of a new typed-argument index.
- `Store::versions_between(cell_id, from, to, asof)`: the stored versions with
  `from <= tx <= to` answering as of A, ascending, with their receipts (a version slice).
- `SliceMember { version, receipt }` (`#[non_exhaustive]`).
- `Store::put_manifest(bytes)`: a manifest, checked by the core (`Manifest::from_json`),
  stored canonical under its entry (returned); idempotent, insert-only; members need not
  be stored. `Resolver::manifest(entry)` of `PgStore` serves it (core 0.3.4's provided
  method, overridden). `Store::member_manifests(receipt_hash)`: the manifests listing a
  receipt.
- `Store::slice_entries(receipt_hash)`, `Store::slice_dependents(entry)`: the slice-entry
  lineage, both ways.
- Migration 3 (`0003_slices.sql`): `cells` and `cell_args` (the typed-argument index,
  filled from the canonical receipt bytes by a trigger on `receipts` and backfilled for
  every stored receipt), `manifests`, `manifest_members`, `slice_edges`; all insert-only.
- The command: `export`/`import` carry manifests (`{"manifest": "<JSON text>"}` lines);
  `import` takes the manifests of vectors; `bench` times the new methods
  (`--slice-cells N`, default 100,000).

### Changed

- `put_receipt` accepts receipts whose `inputs` hold slice entries (core 0.3.4 verifies them
  at level signed) and records each entry; its manifest is not required, before or after
  (SPEC 10.1 needs it only to recompute). `inputs` and `dependents` keep listing receipt
  hashes only. `cell_dependents` also finds the cells reading a cell through a slice whose
  stored manifest lists one of its receipts. (No receipt stored by 0.3.0 has a slice entry,
  so nothing changes for existing data.)
- `put_descriptor` (and `evaluate`, reading a stored descriptor) checks descriptors as
  spec-0.4.0's `FunctionDescriptor`: `signature.order` and argument `extent` are accepted
  (0.3.0 refused them with `E_SCHEMA`, as a spec-0.3.0 verifier must); formula
  descriptors always carry `order`. A descriptor without them is checked as before.
- Requires `datumesh-core` 0.3.4 (was 0.3.3). The `spec` submodule moves to `spec-0.4.0`
  (f3d3e2c).
- `datumesh-store-cli` 0.3.1 depends on `datumesh-store = "=0.3.1"`.

## 0.3.0 (2026-10-24)

For the engine: when a name binding began. `Store` is sealed, and the `Resolver`'s
`evaluate` answers with both times. Breaking (`API-CHANGES-0.3.0.md`): a new required
`Store` method, and the seal, for code outside this crate that implemented `Store`; the
behaviour of `evaluate` for late-signed receipts.

### Added

- `Store::resolve_binding(fn_name, asof) -> Result<Option<Binding>>`: the name binding that
  answers as of A, the one with the latest `tx <= A`, with its function hash and its `tx`
  (when it began). A name bound again to a hash it meant before, even the hash of the
  binding before it, begins again at the later `tx`. Malformed arguments are the core's
  codes, without a query. `resolve_name` is unchanged (it is the binding's `fn_hash`).
- `Binding { fn_hash, tx }` (`#[non_exhaustive]`).
- The command: `bench` times `resolve_binding` and `resolve_name` (100 names with 100
  bindings each).

### Changed

- **`Store` is sealed** (a private supertrait): only this crate implements it. The store is
  the trust boundary (it verifies every receipt against its host's key document before it
  keeps it, and callers rely on what it answers as checked). Code that implemented `Store`
  (a wrapper, an in-memory store for tests) no longer compiles. `Store` is still object-safe
  (`Arc<dyn Store + Send + Sync>`).
- **`Resolver::evaluate` of `PgStore` answers with both times**: the value of a stored
  function as of A is that of `stored_asof`'s version (the latest by tx with `tx <= A` and
  its receipt's `asof <= A`), not `version_asof`'s (tx only). A late-signed receipt (asof
  later than tx) gives a value only from its asof on; until then the version before it, or
  none. Nothing changes when publishers set `asof = tx` (spec-0.3.0's SHOULD). This is
  `datumesh-core` 0.3.3's testkit `AnswerRule::TxAndAsof`, its default, which the
  conformance test runs. `version_asof` keeps its tx-only meaning.
- Requires `datumesh-core` 0.3.3 (was 0.3.2). The `spec` submodule stays at `spec-0.3.0`.
- `datumesh-store-cli` 0.3.0 depends on `datumesh-store = "=0.3.0"`.

## 0.2.0 (2026-10-24)

Additions for the engine: computed versions, answering as of A with both times, cells that
read a cell. No existing method, type or behaviour changes; adding methods to the `Store`
trait is breaking for other implementors of it, hence 0.2.0 (`API-CHANGES-0.2.0.md`).

### Added

- `Store::put_computed(cell_id, tx, receipt_hash)`: a computed version of a cell. Computed
  versions are derived, not facts: insert-only, added in any order (historical backfill),
  keyed on (cell_id, tx, asof) with the receipt's asof (two computed receipts of one cell
  may share a tx and differ in asof). Idempotent; another receipt at an existing key is
  `Error::Conflict` (`hash`: the receipt refused); the receipt must be stored, of the cell,
  at the tx (`NotFound`, `Mismatch`, as for `put_version`). Concurrent writers of one key:
  one wins, the others get `Conflict`.
- `Store::computed_asof(cell_id, asof)`: the greatest asof <= A (ties: the greatest tx).
- `Store::stored_asof(cell_id, asof)`: the latest stored version (by tx) with tx <= A whose
  receipt's asof is also <= A. A late-signed receipt answers from its asof on.
  `version_asof` keeps its tx-only meaning.
- `Store::computed_asof_with_receipt` / `stored_asof_with_receipt`: the answer and its
  receipt's bytes; provided methods, one query in `PgStore` (about 45 % faster than two
  calls).
- `Store::cell_dependents(cell_id)`: the cells of the stored receipts that list any stored
  receipt of the cell among their inputs; ascending, unique.
- `Version::asof`: the receipt's asof, for every method returning a `Version`.
- Migration 2 (`0002_computed_versions.sql`, additive): `receipts.asof` / `asof_at`,
  backfilled from the stored canonical bytes, checked equal to them, and filled from them
  when an insert does not name the column (a 0.1.x writer); the table `computed_versions`
  (insert-only like `versions`, without the tx-order rule). Apply it with
  `datumesh-store migrate`; `migrate --check` knows it.
- The command: `export` writes computed versions (`{"computed":{"asof","cell_id",
  "receipt_hash","tx"}}` lines, after the versions), `import` reads them and still reads
  0.1.x exports; `bench` times the new reads and writes.

## 0.1.2 (2026-10-24)

- Requires `datumesh-core` 0.3.2 (was 0.3.1), which implements specification `spec-0.3.0`:
  an input receipt's `asof` may be at or before the receipt's, an `ok` envelope's receipt
  `asof` at or before the requested one, and `E_EVAL_UNAVAILABLE` when a function cannot be
  evaluated. The tests run the `spec-0.3.0` vectors. No API change.
- The first release published with crates.io Trusted Publishing.

## 0.1.1 (2026-10-22)

No type of the `postgres` driver or of a TLS crate is part of the API any more, except in
the new module `pg_unstable`, which is outside semver until 1.0. TLS through `PoolOptions`.
Published with an API token: Trusted Publishing was refused on the `v0.1.1` run (see 0.1.2).

### Changed (breaking for code that named `postgres` types; 0.1.0 had 16 downloads)

- `pub use postgres` at the crate root: removed. The driver is re-exported as
  `pg_unstable::postgres`, outside semver.
- `migrate::apply(&mut postgres::Client)`, `migrate::catalog(&mut postgres::Client)`,
  `migrate::check(&mut Client, &mut Client)`: they take the store instead,
  `migrate::apply(&PgStore)`, `migrate::catalog(&PgStore)`,
  `migrate::check(live: &PgStore, scratch: &PgStore)`. `apply` holds one pooled connection
  throughout (the advisory lock and the tracking table on one session). A `PgStore` connects
  to an empty database without touching it, so `migrate::apply(&PgStore::connect(url)?)`
  makes the schema.
- `Error::Database(postgres::Error)`: now `Error::Database(DatabaseError)`, an opaque struct
  with `message()` (the server's message, or the driver's text with its causes), `code()`
  (the SQLSTATE, e.g. `42P01`) and the driver's error as `source()` (type erased). Display
  is as before (`database: <message> (<SQLSTATE>)`). For a failure that is not the
  server's, the message now includes the driver's causes (`error performing TLS handshake:
  invalid peer certificate: UnknownIssuer` rather than `error performing TLS handshake`).
- `impl From<postgres::Error> for Error`: removed (the conversion is internal).
- `PgStore::with_connector(f, PoolOptions)`: moved to `pg_unstable::with_connector(f,
  PoolOptions)`, same signature, outside semver. `PgStore::connect_with` covers TLS.
- `PgStore::connect(url)` now uses TLS when the server offers it (the default
  `sslmode=prefer`), verifying the certificate: a server with `ssl=on` and a certificate
  the Mozilla roots do not cover now fails to connect; add its CA, or use
  `sslmode=disable`. In 0.1.0 it never used TLS.

### Added

- TLS: `PgStore::connect_with(url, PoolOptions)`; `connect` and `connect_with` use rustls
  (`tokio-postgres-rustls` 0.14, `rustls` 0.23 with the ring provider chosen per connector,
  no process-wide provider) as the URL's `sslmode` says (`disable`, `prefer`, `require`),
  verifying the server's certificate and host name against the Mozilla roots
  (`webpki-roots`) plus `PoolOptions::tls_root_certificates_pem(pem)`;
  `PoolOptions::tls_webpki_roots(false)` trusts only the added roots. No option accepts any
  certificate.
- `Error::Config(String)`: a root certificate bundle with no certificate, or one that does
  not parse.
- `DatabaseError` (see above).
- `pg_unstable` (outside semver until 1.0): `with_connector`, `Connector` (plain
  `postgres` clients that connect as the store does), `pub use postgres`.
- The command: TLS for every subcommand (`DATABASE_URL`'s `sslmode`), `DATABASE_CA_FILE`
  for roots to trust besides the Mozilla roots; connection errors show their causes. It
  depends on `datumesh-store = "=0.1.1"` exactly (it uses `pg_unstable`).

## 0.1.0 (2026-10-22)

First release, for `datumesh-core` 0.3.1 (specification `spec-0.2.1`).

- `Store` trait (a `datumesh_core::Resolver` that can be written to) and `PgStore` on
  PostgreSQL 16: descriptors checked by the core and stored canonical; receipts verified
  (SPEC 10.1 steps 1-6) against the key document stored for their signer host and stored
  canonical, so nothing unverified enters the store (putting a stored receipt again is
  idempotent and not re-checked, even after its key is revoked); blobs;
  append-only versions over transaction time and name bindings, enforced by triggers and
  serialised per cell / per name; lineage edges; namespaces' key documents. Passes the
  core's resolver test kit as a time-aware resolver.
- Synchronous API (`postgres` driver) with the crate's own small connection pool and
  per-connection prepared statements; typed `Error`. Every `Store` method, reads included,
  returns a `Result` (malformed arguments are `Error::Invalid`, database failures
  `Error::Database`); the `Resolver` methods keep `Option` and log failures with `tracing`.
- `migrate`: embedded SQL migrations with a tracking table, a catalog dump and a schema
  check against a scratch database.
- `datumesh-store` command: `migrate [--check]`, `import`, `export`, `bench`.
