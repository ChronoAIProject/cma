//! The frozen, generation-reserving plan for an explicitly admitted retained home.

use crate::sandbox::ProviderRequest;

use super::{Agent, Sandbox, SandboxModelError, SandboxRuntimeUpdateRequest, SandboxStatus};
use crate::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

pub use crate::retained_runtime_records::{
    RetainedRuntimePolicyBinding, RetainedRuntimeTransition, RetainedRuntimeTransitionRequest,
};

pub trait RetainedRuntimeTransitionValidation<Request: ProviderRequest> {
    fn validate_for(
        &self,
        sandbox: &Sandbox<Request>,
        update: &SandboxRuntimeUpdateRequest,
    ) -> Result<(), SandboxModelError>;
}

impl<Request: ProviderRequest> RetainedRuntimeTransitionValidation<Request>
    for RetainedRuntimeTransition
{
    fn validate_for(
        &self,
        sandbox: &Sandbox<Request>,
        update: &SandboxRuntimeUpdateRequest,
    ) -> Result<(), SandboxModelError> {
        if self.request.sandbox_id != sandbox.id
            || self.request.owner != sandbox.owner
            || self.request.expected_revision >= sandbox.revision
            || update.automatic
            || update.started_at.is_none()
            || update.target_version != self.request.target_image
            || self.successor_generation <= self.request.predecessor.generation
            || self.successor_generation > sandbox.lifecycle.runtime_generation_high_water
        {
            return Err(invalid());
        }
        if update.completed_at.is_none() && sandbox.status == SandboxStatus::Reviving {
            let lease = sandbox.in_flight_operation().ok_or_else(invalid)?;
            if lease.op_id != self.operation_id
                || lease.op_kind != MajorOpKind::ReviveSandbox
                || sandbox.pending_followup_update() != Some(self.request.target_image.as_str())
                || self.successor_generation != sandbox.lifecycle.runtime_generation_high_water
            {
                return Err(invalid());
            }
            // A persisted first leg still names the suspended predecessor.
            // Binding the successor consumes that predecessor.
            if lease.phase == OpExecPhase::Executing
                && sandbox.lifecycle.suspended_runtime.is_some()
            {
                sandbox.validate_retained_source(&self.request)?;
            }
        }
        Ok(())
    }
}

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn admitted_retained_runtime_transition(&self) -> Option<&RetainedRuntimeTransition> {
        let lease = self.in_flight_operation()?;
        if !matches!(
            lease.op_kind,
            MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
        ) {
            return None;
        }
        let update = self
            .runtime_update_request()
            .filter(|request| request.completed_at.is_none())?;
        update
            .retained_transition
            .as_deref()
            .filter(|transition| match lease.op_kind {
                MajorOpKind::ReviveSandbox => transition.operation_id == lease.op_id,
                MajorOpKind::UpdateSandboxImage => {
                    self.admitted_runtime_update_target()
                        == Some(transition.request.target_image.as_str())
                }
                _ => false,
            })
    }

    /// Release a transition only under the writer that proved no replacement
    /// was dispatched. Keep the settled lease, generation floor and home.
    pub fn abort_unstarted_retained_runtime_transition(
        &mut self,
        lease: &ActiveOpLease,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.in_flight_operation() != Some(lease)
            || lease.phase != OpExecPhase::Executing
            || self
                .admitted_retained_runtime_transition()
                .is_none_or(|transition| transition.operation_id != lease.op_id)
            || self.lifecycle.runtime_provision.is_some()
            || self.lifecycle.suspended_runtime.is_none()
            || self.runtime.is_some()
            || cma_types::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        let mut recovery = next.lifecycle.home_recovery.take().ok_or_else(invalid)?;
        let notice = next.lifecycle.paused_notice.clone();
        recovery.resume_pause = None;
        next.lifecycle.cancel_operation();
        next.lifecycle.home_recovery = Some(recovery);
        next.lifecycle.paused_notice = notice;
        next.lifecycle
            .runtime_update
            .as_mut()
            .ok_or_else(invalid)?
            .request = None;
        next.lifecycle.rollback_image = None;
        next.hydrate_pending_followup_update(None)?;
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Paused, at, None)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

/// The reserved runtime generation must exceed existing Agent and operation authority.
pub fn next_replacement_runtime_generation(
    authority_generation: u64,
    agents: &[Agent],
) -> Result<u64, SandboxModelError> {
    let highest = agents
        .iter()
        .filter(|agent| agent.status.is_live())
        .filter_map(|agent| agent.conversation.runtime_generation)
        .fold(authority_generation, u64::max);
    highest.checked_add(1).ok_or_else(invalid)
}

pub fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.retained_runtime_transition")
}
