//! Scheduling and evidence for a fenced Sandbox operation.
use super::lifecycle::ActiveOpLease;
use super::lifecycle_execution_support::invalid_execution;
use super::{
    Sandbox, SandboxCheckpointPublication, SandboxCheckpointRef, SandboxModelError, SandboxStatus,
};

mod checkpoints;
mod runtime_binding;

impl Sandbox {
    /// Release a blocked work claim for a retry under the same operation.
    pub fn retry_lifecycle(
        &mut self,
        ready_at: String,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.require_lifecycle_authority(holder, fence)?;
        if crate::seconds_from_rfc3339(&ready_at).is_none()
            || crate::seconds_from_rfc3339(&at).is_none()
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
    // formal: open — The held parent, runtime, time pair and credential floor use the Revive rule; runtime representation and the validated aggregate write still need coverage.
    pub fn publish_same_image_revival(
        &mut self,
        lease: &ActiveOpLease,
        binding: super::RuntimeBinding,
        at: String,
    ) -> Result<(), SandboxModelError> {
        use super::lifecycle_execution_support::valid_runtime_binding;
        use cma_operation_runner::fenced_timeout::revive_rules::{
            revive_active_parent_matches, ReviveActiveParent,
        };

        if !revive_active_parent_matches(
            ReviveActiveParent {
                status: self.status,
                lease: self.operation_lease(),
                home_resume_pause: self
                    .retained_home_recovery()
                    .map(|home| home.resume_pause.as_ref()),
                suspended: self.lifecycle.suspended_runtime.as_deref(),
                generation: self.lifecycle.runtime_generation_high_water,
                scope_floor: self
                    .credential
                    .service_scope
                    .as_ref()
                    .map(|scope| scope.credential_generation_floor),
                last_grant_floor: self
                    .credential
                    .service_grants
                    .last()
                    .map(|grant| grant.credential_generation_floor),
                credential_generation: self
                    .credential
                    .current
                    .as_ref()
                    .map(|current| current.generation),
            },
            lease,
            &binding,
            valid_runtime_binding(&binding, &binding.bound_at),
            (
                crate::seconds_from_rfc3339(&at),
                crate::seconds_from_rfc3339(&binding.bound_at),
            ),
        ) {
            return Err(invalid_execution());
        }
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
