//! Metadata copied from the head and the completed BSON batch.

use super::{preflight::PublicationBinding, rollover::MAX_APPEND_BATCH};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("batch_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BatchStamp<'a> {
    pub binding: PublicationBinding<'a>,
    pub row_count: i64,
    pub encoded_bytes: i64,
}

// Rule — Bind the retained stamp to the captured head and the observed row count and byte total.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_batch_stamp_rule(head, rows, encoded_bytes, result)))]
pub fn stamp(
    head: PublicationBinding<'_>,
    rows: usize,
    encoded_bytes: i64,
) -> Option<BatchStamp<'_>> {
    if rows > MAX_APPEND_BATCH {
        return None;
    }
    Some(BatchStamp {
        binding: head,
        row_count: rows as i64,
        encoded_bytes,
    })
}
