use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

use super::{
    refused, SandboxEventKind, SandboxStoreError, SandboxUnpublishedRecoveryMutation,
    SandboxUnpublishedRecoveryRequest, SandboxUnpublishedRecoverySnapshot,
};

/// Store implementations must read/fence the complete child sets and compare the
/// current snapshot with the verified one in the same transaction as this write.
pub fn apply_unpublished_runtime_recovery(
    current: &SandboxUnpublishedRecoverySnapshot,
    request: &SandboxUnpublishedRecoveryRequest,
    lease: ActiveOpLease,
) -> Result<SandboxUnpublishedRecoveryMutation, SandboxStoreError> {
    if current != &request.snapshot {
        return Err(SandboxStoreError::Conflict);
    }
    let parent = &current.sandbox;
    if matches!(
        parent.status,
        crate::sandbox::SandboxStatus::Reviving | crate::sandbox::SandboxStatus::Rotating
    ) && parent
        .in_flight_operation()
        .is_none_or(|incumbent| incumbent.phase != OpExecPhase::FencingRollback)
    {
        return Err(SandboxStoreError::Conflict);
    }
    parent
        .validate_operation_successor(&lease, MajorOpKind::UpdateSandboxImage)
        .map_err(|_| refused())?;
    request.proof.validate_for(current)?;
    if request.automatic
        && (current.sandbox.legacy_unpublished_allocation()
            || current.sandbox.automatic_unpublished_recovery_target()
                != Some(request.target_runtime_version.as_str()))
    {
        return Err(refused());
    }
    let now = crate::seconds_from_rfc3339(&request.requested_at).ok_or_else(refused)?;
    if crate::seconds_from_rfc3339(&current.sandbox.updated_at).is_none_or(|at| at > now)
        || request.target_runtime_version.trim().is_empty()
        || request.target_runtime_version.len() > 512
        || request.target_runtime_version.chars().any(char::is_control)
    {
        return Err(refused());
    }
    let sandbox = current
        .sandbox
        .begin_unpublished_runtime_recovery(
            &current.agents,
            &request.proof,
            &request.target_runtime_version,
            request.automatic,
            &request.requested_at,
            lease,
        )
        .map_err(|_| refused())?;
    Ok(SandboxUnpublishedRecoveryMutation {
        sandbox,
        event: SandboxEventKind::RuntimeRecoveryAdmitted {
            previous_status: current.sandbox.status,
            target_runtime_version: request.target_runtime_version.clone(),
            proof: Box::new(request.proof.clone()),
        },
    })
}
