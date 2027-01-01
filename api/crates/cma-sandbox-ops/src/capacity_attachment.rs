//! Observe one bounded attachment attempt for the original accepted claim.

use std::{future::Future, time::Duration};

use layer2_core::sandbox::agent_capacity_recovery::ports::RecoveryError;

use crate::capacity_attachment_routing::{
    recovery_attachment_route, RecoveryAttachmentAction, RecoveryAttachmentFailure,
};

// formal: blocked — Keep the original fifteen-second attachment deadline and its actual observation. | tokio::time::timeout and CapacityRecoveryRuntime::reattach_existing | recovery_attachment_route | capacity_recovery_worker::only_timeout_and_unavailable_retry_the_same_claim
pub async fn attempt_capacity_attachment<T>(
    attach: impl Future<Output = Result<T, RecoveryError>>,
) -> RecoveryAttachmentAction<T, RecoveryError> {
    let observed = tokio::time::timeout(Duration::from_secs(15), attach)
        .await
        .ok()
        .map(|result| result.map_err(|error| (attachment_failure(&error), error)));
    recovery_attachment_route(observed)
}

// formal: blocked — Project the actual runtime refusal without changing its payload. | CapacityRecoveryRuntime error | recovery_attachment_route | capacity_recovery_worker::only_timeout_and_unavailable_retry_the_same_claim
fn attachment_failure(error: &RecoveryError) -> RecoveryAttachmentFailure {
    match error {
        RecoveryError::Disabled => RecoveryAttachmentFailure::Disabled,
        RecoveryError::Unavailable => RecoveryAttachmentFailure::Unavailable,
        RecoveryError::Unauthorized => RecoveryAttachmentFailure::Unauthorized,
        RecoveryError::Conflict => RecoveryAttachmentFailure::Conflict,
        RecoveryError::WorkspaceCapacityFull { .. } => {
            RecoveryAttachmentFailure::WorkspaceCapacityFull
        }
        RecoveryError::InvalidEvidence => RecoveryAttachmentFailure::InvalidEvidence,
        RecoveryError::Disposition(_) => RecoveryAttachmentFailure::Disposition,
    }
}
