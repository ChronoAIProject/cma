use crate::sandbox::{image_rotation_required, SandboxRotationIdentity};

use super::{
    invalid_common_request, invalid_request, schedule, validate_current, ActiveOpLease, Agent,
    MajorOpKind, Sandbox, SandboxImageRotationRequest, SandboxMaintenanceApplication,
    SandboxMaintenanceOutcome, SandboxStatus, SandboxStoreError,
};

const MAX_RUNTIME_VERSION_BYTES: usize = 512;

/// Apply one explicitly requested image update decision to a Sandbox and its complete Agent set.
#[doc(hidden)]
pub fn apply_image_rotation(
    current: &Sandbox,
    agents: &[Agent],
    request: &SandboxImageRotationRequest,
    issue_lease: impl FnOnce(MajorOpKind) -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    validate_image_rotation_request(request)?;
    validate_current(current, &request.sandbox_id)?;

    if matching_rotation(current, &request.expected_runtime_version) {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::AlreadyScheduled,
        ));
    }
    if current.requires_retained_runtime_transition()
        || !image_rotation_required(current, &request.expected_runtime_version)
        || !crate::sandbox::runtime_update_agents_are_idle(agents)
        || current.runtime_update_request().is_none_or(|update| {
            update.completed_at.is_some()
                || update.target_version != request.expected_runtime_version
                || update.failure.is_some()
        })
        || SandboxRotationIdentity::capture(current, agents).is_err()
    {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::NotEligible,
        ));
    }
    let target = request.expected_runtime_version.clone();
    let at = request.requested_at.clone();
    if current.status == SandboxStatus::Paused {
        let lease = issue_lease(MajorOpKind::ReviveSandbox)?;
        return schedule(current, SandboxStatus::Reviving, |sandbox| {
            sandbox.begin_revive_with_followup_update(target, at, lease)
        });
    }
    let lease = issue_lease(MajorOpKind::UpdateSandboxImage)?;
    schedule(current, SandboxStatus::Rotating, |sandbox| {
        sandbox.begin_image_rotation(target, at, lease)
    })
}

#[doc(hidden)]
pub fn validate_image_rotation_request(
    request: &SandboxImageRotationRequest,
) -> Result<(), SandboxStoreError> {
    if invalid_common_request(&request.sandbox_id, &request.requested_at)
        || request.expected_runtime_version.trim().is_empty()
        || request.expected_runtime_version.len() > MAX_RUNTIME_VERSION_BYTES
    {
        return Err(invalid_request());
    }
    Ok(())
}

fn matching_rotation(sandbox: &Sandbox, target: &str) -> bool {
    sandbox.admitted_runtime_update_target() == Some(target)
        || (sandbox.status == SandboxStatus::Reviving
            && sandbox.in_flight_operation().is_some()
            && sandbox.pending_followup_update() == Some(target))
}
