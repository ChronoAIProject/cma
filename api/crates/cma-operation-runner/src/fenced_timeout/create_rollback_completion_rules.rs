//! Settle a Create rollback only from the original transaction or receipt.

use super::Confirmed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_rollback_completion_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateRollbackObservation<S, C> {
    Preflight(Confirmed<()>),
    Staged(Result<Confirmed<()>, S>),
    Aborted(Confirmed<()>),
    Committed,
    Unknown(C),
    Readback(Confirmed<()>),
    Failed(C),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateRollbackAction<S, C> {
    Commit,
    Abort(Result<Confirmed<()>, S>),
    ReadTerminal(C),
    ReturnError(C),
    Finish {
        result: Confirmed<()>,
        wake_outbox: bool,
    },
}

/// A replay read or a commit acknowledgement can wake the outbox. A body
/// that hits the terminal receipt must first leave its transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures create_rollback_completion_result(observed, action),
))]
pub fn create_rollback_completion<S, C>(
    observed: CreateRollbackObservation<S, C>,
) -> CreateRollbackAction<S, C> {
    use CreateRollbackAction::{Abort, Commit, Finish, ReadTerminal, ReturnError};
    match observed {
        CreateRollbackObservation::Staged(Ok(Confirmed::Applied(()))) => Commit,
        CreateRollbackObservation::Staged(result) => Abort(result),
        CreateRollbackObservation::Unknown(error) => ReadTerminal(error),
        CreateRollbackObservation::Failed(error) => ReturnError(error),
        CreateRollbackObservation::Committed => Finish {
            result: Confirmed::Applied(()),
            wake_outbox: true,
        },
        CreateRollbackObservation::Aborted(result) => Finish {
            result,
            wake_outbox: matches!(result, Confirmed::Replayed(())),
        },
        CreateRollbackObservation::Preflight(result)
        | CreateRollbackObservation::Readback(result) => Finish {
            result,
            wake_outbox: matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())),
        },
    }
}
