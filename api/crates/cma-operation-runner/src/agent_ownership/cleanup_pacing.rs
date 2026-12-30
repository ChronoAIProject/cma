//! Admission and result handling for background receiver cleanup.

use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_pacing_spec.rs");

/// Distinguishes an unconfirmed receiver revocation from other handoff errors.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum BackgroundHandoffError {
    ReceiverUnavailable(String),
    Ownership(OwnershipError),
}

impl BackgroundHandoffError {
    // Rule — Return the underlying ownership error exactly. A receiver-specific unavailable error keeps its full reason.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures background_handoff_ownership_error(self, result)))]
    pub fn into_ownership_error(self) -> OwnershipError {
        match self {
            Self::ReceiverUnavailable(detail) => OwnershipError::Unavailable(detail),
            Self::Ownership(error) => error,
        }
    }
}

// Rule — Only an unavailable result before the receiver acknowledgement is a receiver failure. Every other error retains its original ownership classification and payload.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures background_handoff_error_result(acknowledged, error, result)))]
pub fn background_handoff_error(
    acknowledged: bool,
    error: OwnershipError,
) -> BackgroundHandoffError {
    match error {
        OwnershipError::Unavailable(detail) if !acknowledged => {
            BackgroundHandoffError::ReceiverUnavailable(detail)
        }
        error => BackgroundHandoffError::Ownership(error),
    }
}

// Rule — Admit a background cleanup attempt exactly when the Agent has no active cleanup and the process has a spare cleanup slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_attempt_slot_result(agent_active, active_count, capacity, result)))]
pub fn cleanup_attempt_slot(agent_active: bool, active_count: usize, capacity: usize) -> bool {
    !agent_active && active_count < capacity
}
