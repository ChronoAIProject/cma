//! Settle one transactional cold Home progress attempt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_progress_commit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdProgressCommit {
    Committed,
    Retry,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ColdProgressObservation<S, D, E> {
    StartFailed { error: D, transient: bool },
    Applied,
    Refused(S),
    DriverFailed { error: D, transient: bool },
    DomainFailed(E),
    Commit(ColdProgressCommit),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ColdProgressAction<S, D, E> {
    Retry,
    Commit,
    Applied,
    CommitUnresolved,
    DriverError(D),
    AbortRefusal(Result<S, E>),
    AbortThenRetry,
    AbortThenReturn(D),
}

/// Retry a definitive transient failure inside the budget. A commit that
/// remains unresolved stops without writing another Home progress attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures cold_progress_commit_result(attempt, limit, observed, action),
))]
pub fn cold_progress_commit<S, D, E>(
    attempt: usize,
    limit: usize,
    observed: ColdProgressObservation<S, D, E>,
) -> ColdProgressAction<S, D, E> {
    let can_retry = attempt < limit && limit - attempt > 1;
    use ColdProgressAction::*;
    match observed {
        ColdProgressObservation::StartFailed {
            transient: true, ..
        } if can_retry => Retry,
        ColdProgressObservation::StartFailed { error, .. } => DriverError(error),
        ColdProgressObservation::Applied => Commit,
        ColdProgressObservation::Refused(outcome) => AbortRefusal(Ok(outcome)),
        ColdProgressObservation::DriverFailed {
            transient: true, ..
        } if can_retry => AbortThenRetry,
        ColdProgressObservation::DriverFailed { error, .. } => AbortThenReturn(error),
        ColdProgressObservation::DomainFailed(error) => AbortRefusal(Err(error)),
        ColdProgressObservation::Commit(ColdProgressCommit::Committed) => Applied,
        ColdProgressObservation::Commit(ColdProgressCommit::Retry) if can_retry => Retry,
        ColdProgressObservation::Commit(_) => CommitUnresolved,
    }
}
