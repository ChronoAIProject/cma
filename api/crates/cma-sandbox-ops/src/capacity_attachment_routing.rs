//! Route the observed result of the original bounded recovery attachment.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_attachment_routing_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryAttachmentFailure {
    Disabled,
    Unavailable,
    Unauthorized,
    Conflict,
    WorkspaceCapacityFull,
    InvalidEvidence,
    Disposition,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryAttachmentAction<T, E> {
    Attached(T),
    Retry,
    Refuse(E),
}

// Rule — Retry a timed-out or unavailable attachment. Preserve every other observed result and its payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_attachment_route_rule(observed, result)))]
pub fn recovery_attachment_route<T, E>(
    observed: Option<Result<T, (RecoveryAttachmentFailure, E)>>,
) -> RecoveryAttachmentAction<T, E> {
    match observed {
        Some(Ok(attachment)) => RecoveryAttachmentAction::Attached(attachment),
        None | Some(Err((RecoveryAttachmentFailure::Unavailable, _))) => {
            RecoveryAttachmentAction::Retry
        }
        Some(Err((_, error))) => RecoveryAttachmentAction::Refuse(error),
    }
}
