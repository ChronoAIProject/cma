//! Account for isolated checkpoint conflicts without concealing a failed scan.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_sweep_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointConflict {
    AttemptsExhausted,
    IdentityMismatch,
    StateWriteMiss,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CheckpointFailure<E> {
    Conflict(CheckpointConflict),
    Stop(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Default, Debug, PartialEq, Eq)]
pub struct CheckpointConflicts {
    pub attempts_exhausted: u64,
    pub identity_mismatch: u64,
    pub state_write_miss: u64,
}

/// Count a conflict once, then advance to the next Sandbox. Preserve any
/// other failure verbatim so the caller stops before advancing the cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    checkpoint_step_rule(old(counts), final(counts), outcome, result)
))]
pub fn checkpoint_step<E>(
    counts: &mut CheckpointConflicts,
    outcome: Result<(), CheckpointFailure<E>>,
) -> Result<(), E> {
    match outcome {
        Ok(()) => Ok(()),
        Err(CheckpointFailure::Stop(error)) => Err(error),
        Err(CheckpointFailure::Conflict(cause)) => {
            match cause {
                CheckpointConflict::AttemptsExhausted => {
                    counts.attempts_exhausted = counts.attempts_exhausted.saturating_add(1);
                }
                CheckpointConflict::IdentityMismatch => {
                    counts.identity_mismatch = counts.identity_mismatch.saturating_add(1);
                }
                CheckpointConflict::StateWriteMiss => {
                    counts.state_write_miss = counts.state_write_miss.saturating_add(1);
                }
            }
            Ok(())
        }
    }
}
