//! A paused provider object remains durable authority until resumed or deleted.
use super::lifecycle_execution_support::{invalid_execution, valid_runtime_binding};
use super::{RuntimeBinding, Sandbox, SandboxModelError, SandboxStatus};
use cma_operation_runner::fenced_timeout::pause_store_rules::pause_suspend_transition;

impl Sandbox {
    /// Publish Pause after its caller confirms suspension of the exact runtime.
    // formal: blocked — Validate the real aggregate, apply pause_suspend_transition with exact retained runtime, Home, lease and time, and validate the suspended candidate before replacing it. | Model validation and retained field projection | The admitted runtime is transferred to suspended_runtime and the checked successor is validated before replacing the aggregate. | sandbox::suspended_runtime::tests::suspension_keeps_exact_runtime_and_home_authority_and_rejects_forged_publication
    pub fn complete_lifecycle_runtime_suspension(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let (revision, status) = pause_suspend_transition(
            self.status,
            self.runtime.is_some(),
            self.retained_home_recovery().is_some(),
            self.in_flight_operation(),
            holder,
            fence,
            crate::seconds_from_rfc3339(&at),
            self.revision,
        )?;
        let mut next = self.clone();
        next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
        next.work.settle(at.clone());
        next.status = status;
        next.failure = None;
        next.updated_at = at;
        next.revision = revision;
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub(super) fn validate_suspended_runtime(&self) -> Result<(), SandboxModelError> {
        let Some(binding) = self.lifecycle.suspended_runtime.as_deref() else {
            return Ok(());
        };
        if self.runtime.is_some()
            || !valid_runtime_binding(binding, &binding.bound_at)
            || binding.provision_generation.is_none_or(|generation| {
                generation == 0 || generation > self.lifecycle.runtime_generation_high_water
            })
            || self
                .lifecycle
                .home
                .as_ref()
                .is_none_or(|home| home.released || home.attachment().is_none())
            || !matches!(
                self.status,
                SandboxStatus::Paused
                    | SandboxStatus::Reviving
                    | SandboxStatus::Rotating
                    | SandboxStatus::Failed
                    | SandboxStatus::Retiring
            )
        {
            return Err(invalid_execution());
        }
        Ok(())
    }

    pub(super) fn validate_resumed_binding(
        &self,
        binding: &RuntimeBinding,
    ) -> Result<(), SandboxModelError> {
        let Some(previous) = self.lifecycle.suspended_runtime.as_deref() else {
            return Ok(());
        };
        if binding.runtime_id != previous.runtime_id
            || binding.runtime_version
                != self
                    .admitted_runtime_update_target()
                    .unwrap_or(&previous.runtime_version)
            || binding.provision_generation <= previous.provision_generation
            || binding.boot_id.is_none()
            || binding.boot_id == previous.boot_id
        {
            return Err(invalid_execution());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "suspended_runtime_tests.rs"]
mod tests;
