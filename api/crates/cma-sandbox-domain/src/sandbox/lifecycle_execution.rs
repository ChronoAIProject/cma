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
    // formal: core — Validate the incumbent, plan a retry under its exact authority, validate the candidate and publish it. | sandbox_operation::plan_lifecycle_retry
    pub fn retry_lifecycle(
        &mut self,
        ready_at: String,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let retry = crate::sandbox_operation::plan_lifecycle_retry(
            self.status, self.operation_lease(), holder, fence, ready_at, at,
            self.work.attempts, self.revision,
        ).ok_or_else(invalid_execution)?;
        let mut next = self.clone();
        next.work.attempts = retry.attempts;
        next.work.ready_at = retry.ready_at;
        next.work.lease = retry.worker;
        next.revision = retry.revision;
        next.updated_at = retry.updated_at;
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
