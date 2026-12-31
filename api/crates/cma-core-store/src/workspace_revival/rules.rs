//! Decide the owner epoch and the event sequence of a parent revival.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A Sandbox is revived at its stored owner epoch, and at epoch 0 when it has none that is positive.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures revival_epoch_rule(stored, epoch)))]
pub fn revival_epoch(stored: Option<i64>) -> u64 {
    match stored {
        Some(epoch) if epoch > 0 => epoch as u64,
        _ => 0,
    }
}

// Rule — The status event of the revival takes exactly the sequence after the stored one.
#[cfg_attr(verus_keep_ghost, verus_spec(sequence => ensures revival_sequence_rule(stored, sequence)))]
pub fn revival_sequence(stored: Option<i64>) -> Option<i64> {
    match stored {
        Some(last) => last.checked_add(1),
        None => None,
    }
}
