//! Resolve the commit reply before releasing the Create publication reservation.

use super::Confirmed;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_publication_completion_rules_spec.rs");

/// The transaction reply, or the authoritative read after an unknown reply.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateCommitObservation<E> {
    Committed,
    Unknown(E),
    Retry { error: E, write_conflict: bool },
    Failed(E),
    Readback(Confirmed<()>),
}

/// The notifications that follow clearing the reservation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreatePublicationNotice {
    None,
    Sandbox,
    SandboxAndAgents,
    SandboxAgentsAndCommands,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CreateCommitAction<E> {
    ReadTerminal(E),
    ClearAndConsiderRetry(E),
    ReturnError(E),
    ClearAndFinish {
        result: Confirmed<()>,
        notice: CreatePublicationNotice,
    },
}

/// Clear only for a resolved result or a definite commit write conflict.
/// A readback refusal carries no notifications, even though it clears the reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures create_publication_completion_result(observed, prepared, pinned, action),
))]
pub fn create_publication_completion<E>(
    observed: CreateCommitObservation<E>,
    prepared: bool,
    pinned: usize,
) -> CreateCommitAction<E> {
    let result = match observed {
        CreateCommitObservation::Committed => Confirmed::Applied(()),
        CreateCommitObservation::Readback(result) => result,
        CreateCommitObservation::Unknown(error) => return CreateCommitAction::ReadTerminal(error),
        CreateCommitObservation::Retry {
            error,
            write_conflict: true,
        } => return CreateCommitAction::ClearAndConsiderRetry(error),
        CreateCommitObservation::Retry { error, .. } | CreateCommitObservation::Failed(error) => {
            return CreateCommitAction::ReturnError(error);
        }
    };
    let notice = if matches!(result, Confirmed::Applied(()) | Confirmed::Replayed(())) {
        if prepared {
            CreatePublicationNotice::SandboxAndAgents
        } else if pinned > 0 {
            CreatePublicationNotice::SandboxAgentsAndCommands
        } else {
            CreatePublicationNotice::Sandbox
        }
    } else {
        CreatePublicationNotice::None
    };
    CreateCommitAction::ClearAndFinish { result, notice }
}
