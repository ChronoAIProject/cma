//! UTC scheduling and replay fence for the background usage meter.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("minute_checkpoint_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CHECKPOINT_SECONDS: u64 = 60;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CheckpointWatermark {
    pub at: u64,
    pub source_sequence: u64,
    pub source_revision: u64,
}

/// Keep the immutable UTC boundary separate from the Sandbox's write phase.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures paced_cutoff_rule(now, phase, result)))]
pub fn paced_cutoff(now: u64, phase: u64) -> Option<u64> {
    if phase >= CHECKPOINT_SECONDS {
        return None;
    }
    let matured = now.checked_sub(phase)?;
    if matured < CHECKPOINT_SECONDS {
        return None;
    }
    Some(matured - matured % CHECKPOINT_SECONDS)
}

/// Catch up to a closed minute without replaying an already observed cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures minute_record_rule(now, cutoff, created, previous, source, result)))]
pub fn minute_record_at(
    now: u64,
    cutoff: u64,
    created: u64,
    previous: Option<CheckpointWatermark>,
    source: (u64, u64),
) -> Option<u64> {
    if cutoff == 0 || cutoff % CHECKPOINT_SECONDS != 0 || cutoff > now || cutoff < created {
        return None;
    }
    match previous {
        Some(previous) if previous.at >= cutoff => None,
        Some(previous)
            if previous.source_sequence == source.0 && previous.source_revision == source.1 =>
        {
            Some(cutoff)
        }
        // A legacy writer may have advanced the source without capturing
        // its transition. A fresh baseline belongs to the actual read time.
        _ => Some(now),
    }
}

#[cfg(test)]
#[path = "minute_checkpoint/tests.rs"]
mod tests;
