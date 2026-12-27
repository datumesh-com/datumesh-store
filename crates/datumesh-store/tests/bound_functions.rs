//! `Store::bound_functions` (provisional; the word that stops, SPEC 15.12 "can stop"): every function hash a name was ever
//! bound to by a binding that began at or before `asof`, closed ones included, each once, in the order they first began.
//!
//! Both backends answer it with one query over the bindings, so unlike the provided default (which walks back with
//! `resolve_binding` and does not see past a gap) they see the binding that a close and a later binding hide. The default
//! itself is tested against a wrapper: `Store` is sealed, so the wrapper is built as a crate of its own (as
//! store_052_defaults.rs does) and the seal must be the only error, that is, `bound_functions` has a body.

#[macro_use]
mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::*;
use datumesh_core::{ErrorCode, Type};
use datumesh_store::Store;

const NAME: &str = "rates.example.org/fx_rate";
const OTHER: &str = "rates.example.org/other";
const T1: &str = "2024-03-15T16:00:00.000000Z";
const T2: &str = "2024-03-18T10:00:00.000000Z";
const T3: &str = "2024-03-20T08:30:00.000000Z";
const T4: &str = "2024-03-22T00:00:00.000000Z";
const T5: &str = "2024-03-25T00:00:00.000000Z";
const EARLY: &str = "0001-01-01T00:00:00.000000Z";
const END: &str = "9999-12-31T23:59:59.999999Z";

/// Three stored functions of one name's history (other bodies, the same signature).
fn three(s: &dyn Store) -> [String; 3] {
    let mut out = Vec::new();
    for body in ["bound one", "bound two", "bound three"] {
        out.push(s.put_descriptor(&stored_descriptor(&[("k", Type::Number)], body)).unwrap());
    }
    assert_eq!(out.iter().collect::<std::collections::BTreeSet<_>>().len(), 3);
    [out[0].clone(), out[1].clone(), out[2].clone()]
}

fn at(s: &dyn Store, name: &str, asof: &str) -> Vec<String> {
    s.bound_functions(name, asof).unwrap_or_else(|e| panic!("{name} as of {asof}: {e}"))
}

fn several_bindings_and_one_after_the_asof(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, c] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(NAME, &b, T2).unwrap();
    s.bind_name(NAME, &c, T3).unwrap();

    assert_eq!(at(s, NAME, EARLY), Vec::<String>::new());
    assert_eq!(at(s, NAME, "2024-03-15T15:59:59.999999Z"), Vec::<String>::new(), "a microsecond before the first");
    // A binding that began exactly at asof is in.
    assert_eq!(at(s, NAME, T1), std::slice::from_ref(&a));
    assert_eq!(at(s, NAME, "2024-03-17T00:00:00.000000Z"), std::slice::from_ref(&a));
    assert_eq!(
        at(s, NAME, "2024-03-18T09:59:59.999999Z"),
        std::slice::from_ref(&a),
        "the second began a microsecond later"
    );
    assert_eq!(at(s, NAME, T2), [a.clone(), b.clone()]);
    // The third began after asof: it is not in.
    assert_eq!(at(s, NAME, "2024-03-20T08:29:59.999999Z"), [a.clone(), b.clone()]);
    assert_eq!(at(s, NAME, T3), [a.clone(), b.clone(), c.clone()]);
    assert_eq!(at(s, NAME, END), [a.clone(), b.clone(), c.clone()]);
}

fn the_lists_only_grow_with_the_asof_and_hold_the_hash_that_answers(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, c] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(NAME, &b, T2).unwrap();
    s.close_binding(NAME, T3).unwrap();
    s.bind_name(NAME, &c, T4).unwrap();
    let asofs = [EARLY, T1, T2, "2024-03-19T00:00:00.000000Z", T3, "2024-03-21T00:00:00.000000Z", T4, T5, END];
    let mut before: Vec<String> = Vec::new();
    for asof in asofs {
        let now = at(s, NAME, asof);
        assert!(now.starts_with(&before), "{asof}: {now:?} does not continue {before:?}");
        if let Some(h) = s.resolve_name(NAME, asof).unwrap() {
            assert!(now.contains(&h), "{asof}: the hash that answers is among those bound");
        }
        before = now;
    }
    assert_eq!(before, [a, b, c]);
}

fn a_hash_bound_again_is_listed_once_in_the_order_it_first_began(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, c] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(NAME, &b, T2).unwrap();
    // a again: a hash the name meant before.
    s.bind_name(NAME, &a, T3).unwrap();
    assert_eq!(at(s, NAME, T2), [a.clone(), b.clone()]);
    assert_eq!(at(s, NAME, T3), [a.clone(), b.clone()], "a is not listed again");
    assert_eq!(at(s, NAME, END), [a.clone(), b.clone()]);
    // And b again after c: still the order of the first beginnings.
    s.bind_name(NAME, &c, T4).unwrap();
    s.bind_name(NAME, &b, T5).unwrap();
    assert_eq!(at(s, NAME, T4), [a.clone(), b.clone(), c.clone()]);
    assert_eq!(at(s, NAME, END), [a, b, c]);
}

fn the_same_hash_bound_twice_in_a_row_is_listed_once(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, _, _] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(NAME, &a, T2).unwrap();
    assert_eq!(at(s, NAME, T2), std::slice::from_ref(&a));
    assert_eq!(at(s, NAME, END), [a]);
}

fn a_closed_binding_is_listed_and_so_is_a_later_one(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, _] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.close_binding(NAME, T2).unwrap();
    s.bind_name(NAME, &b, T3).unwrap();

    assert_eq!(at(s, NAME, "2024-03-18T09:59:59.999999Z"), std::slice::from_ref(&a));
    // From the close on nothing answers, but the closed binding is still one the name had.
    assert_eq!(s.resolve_name(NAME, T2).unwrap(), None);
    assert_eq!(at(s, NAME, T2), std::slice::from_ref(&a));
    assert_eq!(at(s, NAME, "2024-03-20T08:29:59.999999Z"), std::slice::from_ref(&a), "in the gap");
    // After the gap both: the walk back from the later binding with resolve_binding would end at the gap.
    assert_eq!(at(s, NAME, T3), [a.clone(), b.clone()]);
    assert_eq!(at(s, NAME, END), [a, b]);
}

fn a_closed_name_bound_again_to_the_same_hash_is_listed_once(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, _, _] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.close_binding(NAME, T2).unwrap();
    s.bind_name(NAME, &a, T3).unwrap();
    assert_eq!(at(s, NAME, T2), std::slice::from_ref(&a));
    assert_eq!(at(s, NAME, END), [a]);
}

fn a_name_that_was_closed_and_never_bound_again_still_lists_what_it_had(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, _] = three(s);
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(NAME, &b, T2).unwrap();
    s.close_binding(NAME, T3).unwrap();
    assert_eq!(at(s, NAME, END), [a, b]);
}

fn an_unknown_name_has_none_and_another_names_bindings_do_not_count(b: Backend) {
    let db = TestDb::migrated(b);
    let t = db.store();
    let s: &dyn Store = &*t.0;
    let [a, b, _] = three(s);
    assert_eq!(at(s, NAME, END), Vec::<String>::new(), "nothing bound at all");
    s.bind_name(NAME, &a, T1).unwrap();
    s.bind_name(OTHER, &b, T2).unwrap();
    assert_eq!(at(s, NAME, END), std::slice::from_ref(&a));
    assert_eq!(at(s, OTHER, END), [b]);
    assert_eq!(at(s, "rates.example.org/never_bound", END), Vec::<String>::new());
    assert_eq!(at(s, "other.example.org/fx_rate", END), Vec::<String>::new(), "the same function name, another host");
}

fn malformed_arguments_are_the_cores_codes_without_a_query(b: Backend) {
    // An empty database: a query would fail with Error::Database.
    let db = TestDb::empty(b);
    let s = db.bare_store();
    let code = |r: datumesh_store::Result<Vec<String>>| r.unwrap_err().code();
    for bad in ["", "fx_rate", "rates.example.org/", "Rates.example.org/fx_rate", "rates.example.org/fx-rate"] {
        assert_eq!(code(s.bound_functions(bad, T1)), Some(ErrorCode::CanonName), "{bad}");
    }
    for bad in ["", "\0", "2024-03-15T16:00:00Z", "2024-03-15T16:00:00.000000+00:00", "yesterday"] {
        assert_eq!(code(s.bound_functions(NAME, bad)), Some(ErrorCode::CanonInstant), "{bad}");
    }
    assert!(matches!(s.bound_functions(NAME, T1), Err(datumesh_store::Error::Database(_))));
}

backends!(
    several_bindings_and_one_after_the_asof,
    the_lists_only_grow_with_the_asof_and_hold_the_hash_that_answers,
    a_hash_bound_again_is_listed_once_in_the_order_it_first_began,
    the_same_hash_bound_twice_in_a_row_is_listed_once,
    a_closed_binding_is_listed_and_so_is_a_later_one,
    a_closed_name_bound_again_to_the_same_hash_is_listed_once,
    a_name_that_was_closed_and_never_bound_again_still_lists_what_it_had,
    an_unknown_name_has_none_and_another_names_bindings_do_not_count,
    malformed_arguments_are_the_cores_codes_without_a_query,
);

// ---- the provided default, against a wrapper ------------------------------------------------------------------------

fn lib_source() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs")).unwrap()
}

fn doc_example() -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in lib_source().lines() {
        let l = line.trim_start();
        if l == "/// ```compile_fail" {
            inside = true;
        } else if inside && l == "/// ```" {
            return out;
        } else if inside {
            out.push_str(l.strip_prefix("/// ").or_else(|| l.strip_prefix("///")).unwrap());
            out.push('\n');
        }
    }
    panic!("no compile_fail example in src/lib.rs");
}

fn check(name: &str, source: &str) -> (bool, String) {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\npublish = false\n\n\
             [dependencies]\ndatumesh-store = {{ path = {:?} }}\ndatumesh-core = \"0.4\"\n\n[workspace]\n",
            manifest.to_str().unwrap()
        ),
    )
    .unwrap();
    std::fs::copy(manifest.join("../../Cargo.lock"), dir.join("Cargo.lock")).unwrap();
    std::fs::write(dir.join("src/lib.rs"), source).unwrap();
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["check", "--offline", "--quiet", "--message-format=short", "--color=never"])
        .current_dir(&dir)
        .env("CARGO_TARGET_DIR", PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sealed-target"))
        .env_remove("RUSTFLAGS")
        .output()
        .unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn a_wrapper_that_does_not_delegate_bound_functions_is_refused_only_by_the_seal() {
    let example = doc_example().replace("PgStore", "SqliteStore").replace("Wrapper", "W");
    assert!(example.contains("impl Store for W"), "{example}");
    assert!(!example.contains("bound_functions"), "the wrapper delegates bound_functions:\n{example}");
    let (ok, stderr) = check("sealed_bound_functions_default", &format!("#![allow(dead_code)]\n{example}"));
    assert!(!ok, "an outside implementation of Store compiled:\n{stderr}");
    let errors: Vec<&str> = stderr.lines().filter(|l| l.contains(": error")).collect();
    assert!(!errors.is_empty(), "{stderr}");
    for e in &errors {
        assert!(
            e.contains("error[E0277]") && e.contains("Sealed"),
            "not only the seal (a method without a default?): {e}\n{stderr}"
        );
        assert!(!e.contains("E0046"), "bound_functions has no default: {e}");
    }
}

#[test]
fn the_default_says_in_its_doc_that_it_does_not_see_past_a_gap() {
    let src = lib_source();
    let at = src.find("fn bound_functions(").expect("Store::bound_functions");
    // Provided: a body follows the signature, not a semicolon.
    let rest = &src[at..];
    let end = rest.find(['{', ';']).unwrap();
    assert_eq!(&rest[end..=end], "{", "a provided method: it has a default body");
    // Its doc comment is the lines just above.
    let doc: Vec<&str> = src[..at].lines().rev().skip(1).take_while(|l| l.trim_start().starts_with("///")).collect();
    let doc = doc.into_iter().rev().collect::<Vec<_>>().join("\n");
    assert!(doc.contains("Provisional"), "{doc}");
    assert!(doc.contains("gap"), "the doc says the default does not see past a gap:\n{doc}");
}
