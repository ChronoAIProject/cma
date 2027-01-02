//! Order the abort acknowledgement and reservation release before another Create attempt.

use super::Confirmed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_publication_precommit_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateStagingRefusal<E> {
    Roster(E),
    WriteConflict(E),
    OtherError(E),
    Terminal(Confirmed<()>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreatePrecommitObservation<E> {
    StartFailed {
        error: E,
        aborted: bool,
    },
    Staged(Result<Confirmed<()>, CreateStagingRefusal<E>>),
    Aborted {
        refusal: CreateStagingRefusal<E>,
        confirmed: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreatePrecommitAction<E> {
    Commit,
    Abort(CreateStagingRefusal<E>),
    ClearAndConsiderRetry(E),
    ReturnError(E),
    UnconfirmedRosterAbort,
    UnconfirmedAbort,
    ClearAndReportRoster(E),
    ClearAndReturn(Result<Confirmed<()>, E>),
}

/// Only a staged parent and roster can commit. A confirmed abort releases the
/// reservation, and only the original write-conflict path may retry.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures create_publication_precommit_result(observed, action),
))]
pub fn create_publication_precommit<E>(
    observed: CreatePrecommitObservation<E>,
) -> CreatePrecommitAction<E> {
    use CreatePrecommitAction::*;
    use CreateStagingRefusal::*;

    match observed {
        CreatePrecommitObservation::StartFailed {
            error,
            aborted: true,
        } => ClearAndConsiderRetry(error),
        CreatePrecommitObservation::StartFailed {
            error,
            aborted: false,
        } => ReturnError(error),
        CreatePrecommitObservation::Staged(Ok(Confirmed::Applied(()))) => Commit,
        CreatePrecommitObservation::Staged(Ok(result)) => Abort(Terminal(result)),
        CreatePrecommitObservation::Staged(Err(refusal)) => Abort(refusal),
        CreatePrecommitObservation::Aborted { refusal, confirmed } => match (refusal, confirmed) {
            (WriteConflict(error), true) => ClearAndConsiderRetry(error),
            (WriteConflict(error), false) => ReturnError(error),
            (Roster(error), true) => ClearAndReportRoster(error),
            (Roster(_), false) => UnconfirmedRosterAbort,
            (OtherError(error), true) => ClearAndReturn(Err(error)),
            (Terminal(result), true) => ClearAndReturn(Ok(result)),
            (OtherError(_) | Terminal(_), false) => UnconfirmedAbort,
        },
    }
}
