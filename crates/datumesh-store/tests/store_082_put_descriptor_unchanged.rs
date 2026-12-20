//! Item 8 of 0.7.1 (test writer's): `put_descriptor` itself is unchanged. With datumesh-core's `python` feature off (the
//! default build of this crate's tests) it still refuses a descriptor with the core's `E_SCHEMA`, and stores nothing (core 0.4.1's
//! message is `$.code.lang: this build does not take Python functions`; this crate's lock holds core 0.4.0, which does not know
//! the member `sandbox_checksum` and says `E_SCHEMA at $.code: unexpected member`: the code is what is pinned); the new `put_descriptor_hashed` is a separate method
//! (`store_082_put_descriptor_hashed.rs`). This file does not call the new method, so it compiles before the change and
//! passes: it pins what must not change.

#[macro_use]
mod common;

use common::*;
use datumesh_core::{ErrorCode, Resolver, Type};
use datumesh_store::{SqliteOptions, Store};

const SANDBOX: &str = "sha256:8ef324df54fce56ccc53f49e99481917a2634f579856b4004f24c49dc6ceb79c";

fn python_descriptor() -> Vec<u8> {
    format!(
        r#"{{"code":{{"body":"def f():\n    return []\n","lang":"python","sandbox_checksum":"{SANDBOX}"}},"inputs":["example.org/py/src"],"signature":{{"args":{{"customer":{{"type":"string","valid":false}}}},"order":["customer"],"returns":{{"type":"number","unit":"1"}}}}}}"#
    )
    .into_bytes()
}

#[test]
fn put_descriptor_still_refuses_python_without_the_feature() {
    let db = SqliteDb::migrated();
    let s = db.store_with(SqliteOptions::new());
    let err = s.put_descriptor(&python_descriptor()).expect_err("this build does not take Python functions");
    assert_eq!(err.code(), Some(ErrorCode::Schema), "{err}");
    let n: i64 = db.conn().query_row("SELECT count(*) FROM descriptors", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0, "nothing stored");
    // So the name cannot be bound by this route.
    let hash = datumesh_core::sha256_hex(&datumesh_core::json::parse(&python_descriptor()).unwrap().to_jcs());
    assert!(s.bind_name("example.org/pyf", &hash, "2026-12-01T00:00:00.000000Z").is_err());
}

#[test]
fn a_stored_descriptor_still_goes_through_put_descriptor() {
    let db = SqliteDb::migrated();
    let s = db.store_with(SqliteOptions::new());
    let h = s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "unchanged")).unwrap();
    assert_eq!(h.len(), 64);
    assert!(s.descriptor(&h).is_some());
}
