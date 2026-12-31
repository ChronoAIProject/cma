//! Pure decisions of the last rows of a legacy Agent log.

use cma_kit_mongo::guarded::PreemptionOutcome;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Where the last rows of a legacy log start.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum TerminalHistory<S, C> {
    Trusted(S, C),
    /// The stored proof holds, but it carries no checkpoint.
    WithoutCheckpoint,
    /// Every row must be read and audited.
    Unproved,
}

/// Rule — A trusted summary is used with its own checkpoint, and the log is not read. A trusted summary without a checkpoint is refused. Only a log without a trusted summary is read in full.
#[cfg_attr(verus_keep_ghost, verus_spec(history => ensures terminal_history_rule(trusted, history)))]
pub fn terminal_history<S, C>(trusted: Option<(S, Option<C>)>) -> TerminalHistory<S, C> {
    match trusted {
        Some((summary, Some(checkpoint))) => TerminalHistory::Trusted(summary, checkpoint),
        Some((_, None)) => TerminalHistory::WithoutCheckpoint,
        None => TerminalHistory::Unproved,
    }
}

/// Rule — Only the write that took the next fence closes the row, and it returns that fence. A stale fence and a newer row are a conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures retired_row_fence_rule(outcome, conflict, fence)))]
pub fn retired_row_fence<R>(outcome: PreemptionOutcome, conflict: R) -> Result<u64, R> {
    match outcome {
        PreemptionOutcome::Applied { fence } => Ok(fence),
        PreemptionOutcome::StaleFence | PreemptionOutcome::Superseded => Err(conflict),
    }
}
