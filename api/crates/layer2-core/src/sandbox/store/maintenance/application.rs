use crate::ids::SandboxId;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{
    image_rotation_required, is_platform_stop_pause_candidate, Agent, Sandbox,
    SandboxAgentActivity, SandboxEventKind, SandboxRotationIdentity, SandboxStatus,
};
use crate::{seconds_from_rfc3339, MAX_PAUSE_AFTER_SECONDS, MIN_PAUSE_AFTER_SECONDS};

use super::super::SandboxStoreError;
use super::{
    InactivityPauseCause, SandboxImageRotationRequest, SandboxInactivityPauseRequest,
    SandboxMaintenanceOutcome,
};

const MAX_RUNTIME_VERSION_BYTES: usize = 512;

/// A fully decided mutation which an adapter can persist transactionally.
#[doc(hidden)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxMaintenanceApplication {
    Persist {
        expected_revision: u64,
        sandbox: Box<Sandbox>,
        event: SandboxEventKind,
    },
    Complete(SandboxMaintenanceOutcome),
}

#[cfg(test)]
pub(super) fn apply_inactivity_pause(
    current: &Sandbox,
    live_agents: &[SandboxAgentActivity],
    request: &SandboxInactivityPauseRequest,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    apply_proved_inactivity_pause(current, live_agents, request, false, || {
        super::super::lifecycle_command::memory_lifecycle_lease(
            current,
            MajorOpKind::PauseSandbox,
            &request.requested_at,
        )
    })
}

/// Empty live-Agent evidence is safe only after the store proves the complete
/// child set, pending commands and owner sessions under the same write fences.
#[doc(hidden)]
pub fn apply_proved_inactivity_pause(
    current: &Sandbox,
    live_agents: &[SandboxAgentActivity],
    request: &SandboxInactivityPauseRequest,
    agentless_idle: bool,
    issue_lease: impl FnOnce() -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    validate_inactivity_pause_request(request)?;
    validate_current(current, &request.sandbox_id)?;

    let notice = request.notice();
    if matching_pause(current, &notice) {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::AlreadyScheduled,
        ));
    }
    let empty_runtime = live_agents.is_empty()
        && agentless_idle
        && is_platform_stop_pause_candidate(current, live_agents, &request.requested_at);
    if !cma_sandbox_domain::pause::pause_store_eligible(
        request.eligible(current, live_agents),
        live_agents.len(),
        agentless_idle,
        empty_runtime,
    ) {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::NotEligible,
        ));
    }

    let lease = issue_lease()?;
    schedule(current, SandboxStatus::Pausing, |sandbox| {
        sandbox.begin_pause(request.requested_at.clone(), Some(notice), lease)
    })
}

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
        || !crate::sandbox::runtime_update::runtime_update_agents_are_idle_for(current, agents)
        || current.runtime_update_request().is_none_or(|update| {
            update.is_terminal()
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

/// Plan admission against the complete evidence read by the store transaction.
#[doc(hidden)]
pub fn apply_retained_runtime_transition(
    current: &Sandbox,
    agents: &[Agent],
    request: &crate::sandbox::RetainedRuntimeTransitionRequest,
    requested_at: &str,
    issue_lease: impl FnOnce() -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    validate_current(current, &request.sandbox_id)?;
    let lease = issue_lease()?;
    schedule(current, SandboxStatus::Reviving, |sandbox| {
        sandbox
            .begin_retained_runtime_transition(
                request.clone(),
                agents,
                requested_at.to_owned(),
                lease,
            )
            .map(|_| ())
    })
}

/// Cancel a retained transition while it still has no provider effects.
#[doc(hidden)]
pub fn apply_retained_runtime_abort(
    current: &Sandbox,
    receipt: &crate::sandbox::RetainedRuntimeTransition,
    requested_at: &str,
    lease: &ActiveOpLease,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    validate_current(current, &receipt.request.sandbox_id)?;
    if current.admitted_retained_runtime_transition() != Some(receipt) {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::NotEligible,
        ));
    }
    schedule(current, SandboxStatus::Paused, |sandbox| {
        sandbox.abort_unstarted_retained_runtime_transition(lease, requested_at.to_owned())
    })
}

#[doc(hidden)]
pub fn validate_inactivity_pause_request(
    request: &SandboxInactivityPauseRequest,
) -> Result<(), SandboxStoreError> {
    let threshold = match request.cause {
        InactivityPauseCause::Inactivity | InactivityPauseCause::OperatorInactivity => {
            (MIN_PAUSE_AFTER_SECONDS..=MAX_PAUSE_AFTER_SECONDS)
                .contains(&request.pause_after_seconds)
        }
        InactivityPauseCause::PlatformSpendStop => request.pause_after_seconds == 0,
    };
    if invalid_common_request(&request.sandbox_id, &request.requested_at) || !threshold {
        return Err(invalid_request());
    }
    Ok(())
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

fn schedule(
    current: &Sandbox,
    next_status: SandboxStatus,
    transition: impl FnOnce(&mut Sandbox) -> Result<(), crate::sandbox::SandboxModelError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    let expected_revision = current.revision;
    let mut sandbox = current.clone();
    if transition(&mut sandbox).is_err() {
        return Ok(SandboxMaintenanceApplication::Complete(
            SandboxMaintenanceOutcome::NotEligible,
        ));
    }
    sandbox.validate().map_err(|error| {
        SandboxStoreError::Corrupt(format!("scheduled sandbox is invalid: {error}"))
    })?;
    Ok(SandboxMaintenanceApplication::Persist {
        expected_revision,
        sandbox: Box::new(sandbox),
        event: SandboxEventKind::StatusChanged {
            from: current.status,
            to: next_status,
        },
    })
}

fn validate_current(current: &Sandbox, requested_id: &SandboxId) -> Result<(), SandboxStoreError> {
    if &current.id != requested_id {
        return Err(SandboxStoreError::Corrupt(
            "stored Sandbox key disagrees with its identity".into(),
        ));
    }
    current
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(format!("stored sandbox is invalid: {error}")))
}

fn matching_pause(sandbox: &Sandbox, notice: &str) -> bool {
    sandbox
        .in_flight_operation()
        .is_some_and(|lease| lease.op_kind == MajorOpKind::PauseSandbox)
        && sandbox.lifecycle.paused_notice.as_deref() == Some(notice)
}

fn matching_rotation(sandbox: &Sandbox, target: &str) -> bool {
    sandbox.admitted_runtime_update_target() == Some(target)
        || (sandbox.status == SandboxStatus::Reviving
            && sandbox.in_flight_operation().is_some()
            && sandbox.pending_followup_update() == Some(target))
}

fn invalid_common_request(id: &SandboxId, requested_at: &str) -> bool {
    id.as_str().trim().is_empty() || seconds_from_rfc3339(requested_at).is_none()
}

const fn invalid_request() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("sandbox maintenance request is invalid")
}
