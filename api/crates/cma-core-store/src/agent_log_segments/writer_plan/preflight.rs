//! Batch custody and publication envelope checks before rollover admission.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("preflight_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PublicationBinding<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub last_seq: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreflightRefusal {
    SequenceConflict,
    Corrupt,
}

// Rule — Check that the batch belongs to the current head before checking the key and binary leaf envelope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_preflight_rule(head, batch, key_bytes, generic, leaf_bytes, active_count, result)))]
pub fn preflight(
    head: PublicationBinding<'_>,
    batch: PublicationBinding<'_>,
    key_bytes: usize,
    generic: bool,
    leaf_bytes: usize,
    active_count: i64,
) -> Result<(), PreflightRefusal> {
    if batch.agent != head.agent
        || batch.incarnation != head.incarnation
        || batch.last_seq != head.last_seq
    {
        return Err(PreflightRefusal::SequenceConflict);
    }
    if key_bytes == 0 || key_bytes > 512 || !generic {
        return Err(PreflightRefusal::Corrupt);
    }
    let width_matches = match active_count.checked_mul(32) {
        Some(expected) => expected >= 0 && expected as u128 == leaf_bytes as u128,
        None => leaf_bytes as u128 > i64::MAX as u128,
    };
    if !width_matches {
        return Err(PreflightRefusal::Corrupt);
    }
    Ok(())
}
