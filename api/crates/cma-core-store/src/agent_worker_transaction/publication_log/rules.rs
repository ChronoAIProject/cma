//! Number the entries of one lifecycle log batch.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Entry number `offset` of the batch follows the current head by offset plus one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures log_position_rule(last_seq, offset, result)))]
pub fn log_position(last_seq: u64, offset: usize) -> u64 {
    last_seq.wrapping_add(offset as u64).wrapping_add(1)
}
