//! Scheduling and evidence for a fenced Sandbox operation.

use super::lifecycle_execution_support::invalid_execution;
use super::{
    Sandbox, SandboxCheckpointPublication, SandboxCheckpointRef, SandboxModelError, SandboxStatus,
};
use crate::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::ProviderRequest;

mod checkpoints;
mod runtime_binding;

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Release a blocked work claim for a retry under the same operation.
    pub fn retry_lifecycle(
        &mut self,
        ready_at: String,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.require_lifecycle_authority(holder, fence)?;
        if cma_types::seconds_from_rfc3339(&ready_at).is_none()
            || cma_types::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid_execution());
        }
        let mut next = self.clone();
        next.work.attempts = next
            .work
            .attempts
            .checked_add(1)
            .ok_or_else(invalid_execution)?;
        next.work.ready_at = ready_at;
        next.work.lease = None;
        next.revision = self.revision.checked_add(1).ok_or_else(invalid_execution)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Apply the parent publication from a verified same-image reopen batch.
    /// The store commits the matching receipt and Agent outcomes in the same write.
    pub fn publish_same_image_revival(
        &mut self,
        lease: &ActiveOpLease,
        binding: super::RuntimeBinding,
        at: String,
    ) -> Result<(), SandboxModelError> {
        use super::lifecycle_execution_support::valid_runtime_binding;

        let home = self
            .retained_home_recovery()
            .ok_or_else(invalid_execution)?;
        if self.in_flight_operation() != Some(lease)
            || lease.op_kind != MajorOpKind::ReviveSandbox
            || lease.phase != OpExecPhase::Executing
            || home.resume_pause.is_some()
            || self.lifecycle.suspended_runtime.is_none()
            || !valid_runtime_binding(&binding, &binding.bound_at)
            || binding.provision_generation != Some(self.lifecycle.runtime_generation_high_water)
            || self.needs_service_access_credential()
            || cma_types::seconds_from_rfc3339(&at).is_none_or(|at| {
                cma_types::seconds_from_rfc3339(&binding.bound_at).is_none_or(|bound| at < bound)
            })
        {
            return Err(invalid_execution());
        }
        self.validate_resumed_binding(&binding)?;
        self.apply_claimed(
            &lease.owner_member,
            lease.op_fence,
            at.clone(),
            at.clone(),
            |next| {
                next.runtime = Some(binding);
                next.lifecycle.suspended_runtime = None;
                next.lifecycle.cancel_operation();
                next.transition(SandboxStatus::Active, at, None)
            },
        )
    }
}
