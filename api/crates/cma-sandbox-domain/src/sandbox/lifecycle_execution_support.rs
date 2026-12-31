use crate::sandbox::ProviderRequest;

use super::{RuntimeBinding, Sandbox, SandboxModelError};
use crate::sandbox_operation::{
    begin_lifecycle_write, finish_lifecycle_write, lifecycle_authorizes, lifecycle_claim, LifecycleSchedule,
};

impl<Request: ProviderRequest> Sandbox<Request> {
    // formal: core — Check initial claim authority, apply the supplied mutation to a clone, and check the original lease and observed successor before publication. | sandbox_operation::begin_lifecycle_write, sandbox_operation::finish_lifecycle_write
    pub fn apply_claimed<T>(
        &mut self,
        holder: &str,
        fence: u64,
        ready_at: String,
        at: String,
        mutate: impl FnOnce(&mut Sandbox<Request>) -> Result<T, SandboxModelError>,
    ) -> Result<T, SandboxModelError> {
        self.validate()?;
        let start = begin_lifecycle_write(
            self.status, self.operation_lease(), holder, fence, self.revision, ready_at, at,
        ).ok_or_else(invalid_execution)?;
        let mut next = self.clone();
        let result = mutate(&mut next)?;
        let update = finish_lifecycle_write(
            start, next.status, next.operation_lease(), next.revision,
        ).ok_or_else(invalid_execution)?;
        match update.schedule {
            LifecycleSchedule::Reset(ready_at) => next.work.reset_schedule(ready_at),
            LifecycleSchedule::Settle(ready_at) => next.work.settle(ready_at),
        }
        next.revision = update.revision;
        next.updated_at = update.updated_at;
        next.validate()?;
        *self = next;
        Ok(result)
    }

    // formal: core — Validate the aggregate before checking the retained executing lifecycle claim. | sandbox_operation::lifecycle_claim
    pub fn require_lifecycle_claim(&self) -> Result<(), SandboxModelError> {
        self.validate()?;
        if lifecycle_claim(self.status, self.operation_lease()).is_none() {
            return Err(invalid_execution());
        }
        Ok(())
    }

    // formal: core — Check the original holder and fence on the retained lifecycle claim. | sandbox_operation::lifecycle_authorizes
    pub fn require_lifecycle_authority(
        &self,
        holder: &str,
        fence: u64,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !lifecycle_authorizes(self.status, self.operation_lease(), holder, fence) {
            return Err(invalid_execution());
        }
        Ok(())
    }
}

// formal: core — Check the retained runtime binding and the supplied publication time. | sandbox_operation::lifecycle_binding_matches
pub fn valid_runtime_binding(binding: &RuntimeBinding, at: &str) -> bool {
    crate::sandbox_operation::lifecycle_binding_matches(binding, at)
}

// formal: no decision — Return the fixed execution validation error.
pub const fn invalid_execution() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.lifecycle.execution")
}
