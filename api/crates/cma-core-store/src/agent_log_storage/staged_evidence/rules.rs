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
