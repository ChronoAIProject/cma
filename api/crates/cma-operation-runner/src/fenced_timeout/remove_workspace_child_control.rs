//! Classify errors from the Agent controls used by Workspace removal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_child_control_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalChildControlFailure<E> {
    CreditRestricted,
    NotFound,
    StatusConflict,
    WorkConflict,
    StopReasonConflict,
    Conflict,
    RestartEvidenceRequired,
    RestartTurnUnsettled,
    WorktreeRecoveryConflict,
    LimitReached,
    Corrupt(E),
    Unavailable(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalChildControlError<E> {
    Corrupt(E),
    Unavailable(E),
    Conflict,
}

/// Rule — Preserve the original corruption or availability detail. Map every
/// other child-control refusal to Conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_child_control_error_result(failure, result)))]
pub fn removal_child_control_error<E>(
    failure: RemovalChildControlFailure<E>,
) -> RemovalChildControlError<E> {
    match failure {
        RemovalChildControlFailure::Corrupt(detail) => RemovalChildControlError::Corrupt(detail),
        RemovalChildControlFailure::Unavailable(detail) => {
            RemovalChildControlError::Unavailable(detail)
        }
        RemovalChildControlFailure::CreditRestricted
        | RemovalChildControlFailure::NotFound
        | RemovalChildControlFailure::StatusConflict
        | RemovalChildControlFailure::WorkConflict
        | RemovalChildControlFailure::StopReasonConflict
        | RemovalChildControlFailure::Conflict
        | RemovalChildControlFailure::RestartEvidenceRequired
        | RemovalChildControlFailure::RestartTurnUnsettled
        | RemovalChildControlFailure::WorktreeRecoveryConflict
        | RemovalChildControlFailure::LimitReached => RemovalChildControlError::Conflict,
    }
}
