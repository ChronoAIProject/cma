//! Exact row admission and write selection for staged Agent log evidence.

use crate::agent_log_reader_rules::{staged_batch_bytes, staged_insert_only};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchInsertion<'a> {
    pub row_key: &'a str,
    pub row_bytes: usize,
    pub batch_bytes: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures staged_insertion_plan(rows, used, previous, id, size, plan)))]
pub fn insertion(
    rows: usize,
    used: usize,
    previous: Option<usize>,
    id: &str,
    size: usize,
) -> Option<BatchInsertion<'_>> {
    match staged_batch_bytes(rows, used, previous, size) {
        Some(batch_bytes) => Some(BatchInsertion {
            row_key: id,
            row_bytes: size,
            batch_bytes,
        }),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchWrite<K> {
    Insert,
    Replace {
        filter: (&'static str, K),
        upsert: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures staged_ordered_row_write(key, kind, plan)))]
pub fn row_write<K>(key: K, kind: &str) -> BatchWrite<K> {
    if staged_insert_only(kind) {
        BatchWrite::Insert
    } else {
        BatchWrite::Replace {
            filter: ("_id", key),
            upsert: true,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchRow<'a, R> {
    pub key: &'a str,
    pub kind: Option<&'a str>,
    pub row: &'a R,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BatchStep<'a, R> {
    Write {
        row: &'a R,
        write: BatchWrite<&'a str>,
    },
    InvalidRow,
}

/// Select one step for every retained row in the map's order. A malformed row
/// stays in its original position so an earlier write error still wins.
#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures staged_batch_steps(rows@, steps@)))]
pub fn batch_steps<'a, R>(rows: &[BatchRow<'a, R>]) -> Vec<BatchStep<'a, R>> {
    let mut steps = Vec::with_capacity(rows.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), steps@.len() == index,
            forall |i: int| 0 <= i < index ==> staged_batch_step(rows@[i], #[trigger] steps@[i]),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let BatchRow { key, kind, row } = &rows[index];
        let step = match kind {
            Some(kind) => BatchStep::Write {
                row: *row,
                write: row_write(*key, kind),
            },
            None => BatchStep::InvalidRow,
        };
        steps.push(step);
        index += 1;
    }
    steps
}
