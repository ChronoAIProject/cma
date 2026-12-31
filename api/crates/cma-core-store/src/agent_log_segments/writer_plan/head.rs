//! Successor coordinates of a publication head after its seal is accepted.

use super::{
    encoding::MAX_ENCODED_SEQUENCE,
    rollover::{RolloverAction, SourceFormat},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("head_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadCoordinates {
    pub active_ordinal: i64,
    pub active_start_seq: i64,
    pub revision: i64,
    pub last_seq: i64,
    pub active_count: i64,
    pub active_bytes: i64,
    pub lifetime_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HeadRefusal {
    Corrupt,
    SequenceConflict,
}

// Rule — Advance the stored head by the encoded batch, applying the seal and source revision rules in refusal order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_head_successor(current, source, action, batch, result)))]
pub fn successor(
    current: HeadCoordinates,
    source: SourceFormat,
    action: &RolloverAction,
    batch: (i64, i64),
) -> Result<HeadCoordinates, HeadRefusal> {
    let (active_ordinal, active_start_seq, prior_count, prior_bytes) = match action {
        RolloverAction::Append => (
            current.active_ordinal,
            current.active_start_seq,
            current.active_count,
            current.active_bytes,
        ),
        RolloverAction::Seal => {
            let Some(ordinal) = current.active_ordinal.checked_add(1) else {
                return Err(HeadRefusal::Corrupt);
            };
            let Some(first) = current.last_seq.checked_add(1) else {
                return Err(HeadRefusal::Corrupt);
            };
            (ordinal, first, 0, 0)
        }
    };
    let revision = match source {
        SourceFormat::Legacy => 1,
        SourceFormat::Segmented => {
            let Some(revision) = current.revision.checked_add(1) else {
                return Err(HeadRefusal::Corrupt);
            };
            revision
        }
    };
    let Some(last_seq) = current.last_seq.checked_add(batch.0) else {
        return Err(HeadRefusal::SequenceConflict);
    };
    if last_seq > MAX_ENCODED_SEQUENCE {
        return Err(HeadRefusal::SequenceConflict);
    }
    let Some(active_count) = prior_count.checked_add(batch.0) else {
        return Err(HeadRefusal::Corrupt);
    };
    let Some(active_bytes) = prior_bytes.checked_add(batch.1) else {
        return Err(HeadRefusal::Corrupt);
    };
    let Some(lifetime_bytes) = current.lifetime_bytes.checked_add(batch.1) else {
        return Err(HeadRefusal::Corrupt);
    };
    Ok(HeadCoordinates {
        active_ordinal,
        active_start_seq,
        revision,
        last_seq,
        active_count,
        active_bytes,
        lifetime_bytes,
    })
}
