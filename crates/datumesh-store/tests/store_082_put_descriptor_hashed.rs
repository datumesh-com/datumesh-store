//! Item 8 of 0.7.1 (test writer's, written before the code): a default build (no `python` feature of datumesh-core)
//! can keep the descriptor of a Python function whose hash it can check, so that datumesh-local can bind its name and
//! read its published cells (PLAN-071-python-cell-read.md, with the decisions of 20 Dec: a separate trait method, not a
//! fallback inside `put_descriptor`).
//!
//! The method these tests use (the implementer may pick another name; the tests are then renamed in one place):
//!
//! ```text
//! fn put_descriptor_hashed(&self, bytes: &[u8], expected_hash: &str) -> Result<String>
//! ```
//!
//! on `Store`, with a default body that returns an "unsupported" error, implemented for `SqliteStore`. It checks that the
//! SHA-256 of the JCS form of the parsed JSON (core's `json::parse`, `Value::to_jcs`, `sha256_hex`) equals
//! `expected_hash`, and stores that JSON without the descriptor schema parse (which refuses `lang: python` when core's
//! `python` feature is off). A wrong hash is an error and nothing is stored. It returns the hash.
//!
//! Choices made here, where the decisions left room:
//! * A descriptor that is NOT Python goes through the new method too, and is accepted when its hash is right (the
//!   method does not look at `lang`; the choice of path by language is datumesh-local's, decision 2).
//! * What is not JSON at all is refused, whatever the hash says (the JCS form needs a parse).
//! * The `descriptor_inputs` index (0.5.1) is written as `put_descriptor` writes it: the freshness walk reads it.
//!   Not pinned for PostgreSQL: its `put_descriptor_hashed` is the trait's default (unsupported); these tests run on
//!   SQLite only.
//!
//! Before the change: the file does not compile (`put_descriptor_hashed` does not exist), which is the right reason.
//! `store_082_put_descriptor_unchanged.rs` (a separate file, so that it compiles) pins that `put_descriptor` itself
//! still refuses Python with the feature off.

#[macro_use]
mod common;

use common::*;
use datumesh_core::json::{self, Value};
use datumesh_core::{sha256_hex, Resolver, Type};
use datumesh_store::{SqliteOptions, Store};

const NAME: &str = "example.org/pyf";
const T1: &str = "2026-12-01T00:00:00.000000Z";
const SANDBOX: &str = "sha256:8ef324df54fce56ccc53f49e99481917a2634f579856b4004f24c49dc6ceb79c";

/// A Python function's descriptor as published, NOT in canonical form (spaces, members out of order): the hash is of
/// the JCS form of what it parses to.
fn python_descriptor() -> Vec<u8> {
    format!(
        r#"{{
  "signature": {{"returns": {{"type": "number", "unit": "1"}}, "order": ["customer"],
                 "args": {{"customer": {{"valid": false, "type": "string"}}}}}},
  "inputs": ["example.org/py/src"],
  "code": {{"sandbox_checksum": "{SANDBOX}", "lang": "python", "body": "def f():\n    return []\n"}}
}}"#
    )
    .into_bytes()
}

fn jcs_of(bytes: &[u8]) -> Vec<u8> {
    json::parse(bytes).unwrap().to_jcs()
}

fn hash_of(bytes: &[u8]) -> String {
    sha256_hex(&jcs_of(bytes))
}

fn store(db: &SqliteDb) -> datumesh_store::SqliteStore {
    db.store_with(SqliteOptions::new())
}

fn rows(db: &SqliteDb, sql: &str) -> i64 {
    db.conn().query_row(sql, [], |r| r.get(0)).unwrap()
}

#[test]
fn a_python_descriptor_with_the_right_hash_is_stored_and_its_name_binds() {
    let db = SqliteDb::migrated();
    let s = store(&db);
    let bytes = python_descriptor();
    let hash = hash_of(&bytes);

    // The same descriptor is refused by put_descriptor in this build (the other file pins that); the new method takes it.
    let got = s.put_descriptor_hashed(&bytes, &hash).expect("the right hash is accepted");
    assert_eq!(got, hash, "it returns the function hash");

    // Stored: readable by its hash, in JCS form (the same JSON as given).
    let stored = s.descriptor(&hash).expect("the descriptor is held").into_owned();
    assert_eq!(jcs_of(&stored), jcs_of(&bytes), "the same JSON");
    assert_eq!(sha256_hex(&jcs_of(&stored)), hash);
    let v: Value = json::parse(&stored).unwrap();
    assert_eq!(v.get("code").and_then(|c| c.get("lang")).and_then(Value::as_str), Some("python"));

    // bind_name, which refuses a hash with no stored descriptor, now works, and the name resolves.
    s.bind_name(NAME, &hash, T1).expect("bind_name accepts the held descriptor");
    assert_eq!(s.resolve_name(NAME, T1).unwrap().as_deref(), Some(hash.as_str()));
    let binding = s.resolve_binding(NAME, T1).unwrap().expect("a binding");
    assert_eq!((binding.fn_hash.as_str(), binding.tx.as_str()), (hash.as_str(), T1));

    // The inputs' index of put_descriptor (0.5.1) is kept: one row for the one input.
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptors"), 1);
    assert_eq!(
        rows(
            &db,
            &format!(
                "SELECT count(*) FROM descriptor_inputs WHERE fn_hash = '{hash}' AND input_name = 'example.org/py/src'"
            )
        ),
        1
    );

    // Idempotent: the same call again returns the same hash and adds nothing.
    assert_eq!(s.put_descriptor_hashed(&bytes, &hash).unwrap(), hash);
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptors"), 1);
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptor_inputs"), 1);

    // And after the store is opened again (it is durable).
    drop(s);
    let again = store(&db);
    assert!(again.descriptor(&hash).is_some());
    assert_eq!(again.resolve_name(NAME, T1).unwrap().as_deref(), Some(hash.as_str()));
}

#[test]
fn a_wrong_hash_is_refused_and_nothing_is_stored() {
    let db = SqliteDb::migrated();
    let s = store(&db);
    let bytes = python_descriptor();
    let right = hash_of(&bytes);

    // The hash of other content (one character of the body changed), and an arbitrary well-formed hash.
    let tampered = String::from_utf8(bytes.clone()).unwrap().replace("return []", "return [1]").into_bytes();
    assert_ne!(hash_of(&tampered), right);
    for wrong in [hash_of(&tampered), "0".repeat(64), right.to_uppercase(), "abc".to_string(), String::new()] {
        assert!(s.put_descriptor_hashed(&bytes, &wrong).is_err(), "a wrong hash ({wrong:?}) is refused");
    }
    // The tampered bytes under the hash of the original are refused too.
    assert!(s.put_descriptor_hashed(&tampered, &right).is_err(), "the bytes are not the ones the hash names");

    // Nothing was stored: no descriptor, no input row, and the name cannot be bound.
    assert!(s.descriptor(&right).is_none());
    assert!(s.descriptor(&hash_of(&tampered)).is_none());
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptors"), 0);
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptor_inputs"), 0);
    assert!(s.bind_name(NAME, &right, T1).is_err(), "bind_name refuses a hash with no stored descriptor");
    assert_eq!(s.resolve_name(NAME, T1).unwrap(), None);
}

#[test]
fn what_is_not_json_is_refused_whatever_the_hash() {
    let db = SqliteDb::migrated();
    let s = store(&db);
    for junk in [&b"not json"[..], b"", b"{\"a\":1,\"a\":2}", b"{\"code\": "] {
        let hash = sha256_hex(junk);
        assert!(s.put_descriptor_hashed(junk, &hash).is_err(), "{:?} is refused", String::from_utf8_lossy(junk));
    }
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptors"), 0);
}

#[test]
fn a_descriptor_that_is_not_python_goes_through_the_method_too() {
    // The choice: the method checks the hash and stores; it does not look at `lang`.
    let db = SqliteDb::migrated();
    let s = store(&db);
    let bytes = stored_descriptor(&[("k", Type::Number)], "not-python");
    let hash = hash_of(&bytes);
    assert_eq!(s.put_descriptor_hashed(&bytes, &hash).unwrap(), hash);
    // The same hash as put_descriptor gives (the schema parse and the hash agree on a valid descriptor).
    let other = SqliteDb::migrated();
    assert_eq!(store(&other).put_descriptor(&bytes).unwrap(), hash);
    // And a wrong hash is refused for it as for any.
    assert!(s.put_descriptor_hashed(&bytes, &"1".repeat(64)).is_err());
    assert_eq!(rows(&db, "SELECT count(*) FROM descriptors"), 1);
}

#[test]
fn the_method_is_reached_through_a_trait_object_and_the_default_build_still_reads_what_it_stored() {
    // Store stays object-safe: the engine and the mesh hold it as `dyn Store`.
    let db = SqliteDb::migrated();
    let s = store(&db);
    let obj: &dyn Store = &s;
    let bytes = python_descriptor();
    let hash = hash_of(&bytes);
    assert_eq!(obj.put_descriptor_hashed(&bytes, &hash).unwrap(), hash);
    assert!(obj.descriptor(&hash).is_some());
}
