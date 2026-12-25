//! Store, two writers on one database at once (track 1, 25 Dec; PostgreSQL only; test writer's). Two stores (two pools) on
//! one database and a barrier, so that both start each round together.
//!
//! 1. `put_computed_many`: 256 shared computed versions, writer A gives them in one order and writer B in the opposite, about
//!    20 rounds (50 were run once on 25 Dec 2026, no error; 20 keep the test short), fresh versions each round: no error, every outcome `Written` (the same receipts), in the caller's order; round 0
//!    holds a conflict (another receipt already at one key) at a known place, and its outcome is at that place for both orders.
//! 2. `put_cells` with receipts only (version None): each writer stores NEW cells of the same two functions, mixed, 256 a call,
//!    many rounds: no error (the statement trigger of migration 15 raises `cell_counts` in no fixed order: a deadlock between
//!    the writers would show as an error), and at the end `cell_counts` equals the number of cells of each function. It depends
//!    on timing: a pass on an older commit proves nothing.

#[macro_use]
mod common;

use std::sync::Barrier;

use common::*;
use datumesh_core::{Receipt, Type};
use datumesh_store::{CellWrite, ComputedOutcome, ComputedWrite, Lineage, Store};

const F: &str = "1111111111111111111111111111111111111111111111111111111111111111";
/// 50 rounds were run once on 25 Dec 2026 with no error; 20 keep the run short (50 took 357 s).
const ROUNDS: usize = 20;
const N: usize = 256;

fn inst(minutes: usize) -> String {
    format!("2024-03-{:02}T{:02}:{:02}:00.000000Z", 2 + minutes / 1440, (minutes / 60) % 24, minutes % 60)
}

fn lineage() -> Lineage {
    Lineage {
        fns: vec![F.to_string()],
        names: vec!["slices.example.org/f".to_string()],
        name_fns: vec![F.to_string()],
        hosts: vec![SLICE_HOST.to_string()],
        input_licences: vec![],
    }
}

#[test]
fn two_writers_give_the_same_computed_versions_in_opposite_orders() {
    let db = PgDb::migrated();
    let (sa, sb) = (db.store(), db.store());
    put_vector_keys(&sa, &vector("receipt/stored-number"));
    let input = sa.put_receipt(&stored_number_at("1.1", "2024-03-01T00:00:00.000000Z")).unwrap();
    let cell = Receipt::from_json(&lineage_with(&[&input], "1", &inst(1), &inst(1))).unwrap().cell().id();
    let l = lineage();
    let conflict_at = 100;
    for round in 0..ROUNDS {
        // 256 fresh versions: their receipts stored first.
        let keys: Vec<(String, String)> = (0..N)
            .map(|i| {
                let tx = inst(100 + round * N + i);
                let bytes = lineage_with(&[&input], &format!("{}", 1000 + round * N + i), &tx, &tx);
                let hash = Receipt::from_json(&bytes).unwrap().hash().to_string();
                sa.put_receipt(&bytes).unwrap();
                (tx, hash)
            })
            .collect();
        if round == 0 {
            // Another receipt is already the computed version at one key.
            let (tx, _) = &keys[conflict_at];
            let other = sa.put_receipt(&lineage_with(&[&input], "999999", tx, tx)).unwrap();
            sa.put_computed(&cell, tx, &other).unwrap();
        }
        let born = format!("2025-02-{:02}T00:00:00.000000Z", 1 + round % 28);
        let items: Vec<ComputedWrite<'_>> =
            keys.iter().map(|(tx, h)| ComputedWrite::new(&cell, tx, h, &l, (round as i64 + 1, &born))).collect();
        let reversed: Vec<ComputedWrite<'_>> = items.iter().rev().copied().collect();
        let barrier = Barrier::new(2);
        let (ra, rb) = std::thread::scope(|s| {
            let a = s.spawn(|| {
                barrier.wait();
                sa.put_computed_many(&items)
            });
            let b = s.spawn(|| {
                barrier.wait();
                sb.put_computed_many(&reversed)
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        let (ra, rb) = (
            ra.unwrap_or_else(|e| panic!("round {round}, A: {e:?}")),
            rb.unwrap_or_else(|e| panic!("round {round}, B: {e:?}")),
        );
        assert_eq!((ra.len(), rb.len()), (N, N), "one outcome for each item");
        for j in 0..N {
            let (conflict_a, conflict_b) = (round == 0 && j == conflict_at, round == 0 && N - 1 - j == conflict_at);
            let outcome = |conflict: bool| if conflict { ComputedOutcome::Conflict } else { ComputedOutcome::Written };
            assert_eq!(ra[j], outcome(conflict_a), "round {round}: A's outcome at {j}");
            // B gave the items in the opposite order: its outcome at index j is for item N-1-j.
            assert_eq!(rb[j], outcome(conflict_b), "round {round}: B's outcome at {j}");
        }
    }
    assert_eq!(
        db.client().query_one("SELECT count(*) FROM computed_versions", &[]).unwrap().get::<_, i64>(0),
        (ROUNDS * N) as i64
    );
}

#[test]
fn two_writers_storing_new_cells_of_the_same_two_functions_do_not_deadlock_and_the_counts_are_right() {
    const ROUNDS: usize = 30;
    let db = PgDb::migrated();
    let (sa, sb) = (db.store(), db.store());
    sa.put_namespace(SLICE_HOST, &slice_keydoc(), VALIDATED_AT).unwrap();
    let f1 = sa.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "f1")).unwrap();
    let f2 = sa.put_descriptor(&stored_descriptor(&[("k", Type::Number)], "f2")).unwrap();
    for round in 0..ROUNDS {
        // Each writer's 256 receipts: its own cells (A even k, B odd k), the two functions mixed, in a different order.
        let batch = |odd: usize, flip: bool| -> Vec<Vec<u8>> {
            let mut v: Vec<Vec<u8>> = (0..N)
                .map(|i| {
                    let k = 2 * (round * N + i) + odd;
                    let (name, h) = if (i + usize::from(flip)) % 2 == 0 { ("f1", &f1) } else { ("f2", &f2) };
                    let c = slice_cell(name, h, &[("k", sc(Type::Number, &k.to_string()))]);
                    slice_receipt(&c, "1", "2024-01-01T00:00:00.000000Z", "2024-01-01T00:00:00.000000Z")
                })
                .collect();
            if flip {
                v.reverse();
            }
            v
        };
        let (ba, bb) = (batch(0, false), batch(1, true));
        let (wa, wb): (Vec<CellWrite<'_>>, Vec<CellWrite<'_>>) = (
            ba.iter().map(|b| CellWrite::new(b, None)).collect(),
            bb.iter().map(|b| CellWrite::new(b, None)).collect(),
        );
        let barrier = Barrier::new(2);
        let (ra, rb) = std::thread::scope(|s| {
            let a = s.spawn(|| {
                barrier.wait();
                sa.put_cells(&wa)
            });
            let b = s.spawn(|| {
                barrier.wait();
                sb.put_cells(&wb)
            });
            (a.join().unwrap(), b.join().unwrap())
        });
        ra.unwrap_or_else(|e| panic!("round {round}, A: {e:?}"));
        rb.unwrap_or_else(|e| panic!("round {round}, B: {e:?}"));
    }
    // cell_counts equals the number of cells of each function.
    let mut c = db.client();
    for (name, h) in [("f1", &f1), ("f2", &f2)] {
        let counted: i64 =
            c.query_one("SELECT COALESCE(sum(n), 0)::bigint FROM cell_counts WHERE fn_hash = $1", &[h]).unwrap().get(0);
        let cells: i64 = c.query_one("SELECT count(*) FROM cells WHERE fn_hash = $1", &[h]).unwrap().get(0);
        assert_eq!(cells, (ROUNDS * N) as i64, "{name}: the cells stored (2 writers x 128 a round)");
        assert_eq!(counted, cells, "{name}: cell_counts equals the number of cells");
    }
}
