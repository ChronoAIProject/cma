//! A paused provider object remains durable authority until resumed or deleted.
use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::lifecycle_execution_support::{invalid_execution, valid_runtime_binding};
use super::runtime_history_rules::{
    suspended_runtime_choice, suspended_runtime_generation, suspended_runtime_home,
    suspended_runtime_status,
};
use super::{RuntimeBinding, Sandbox, SandboxModelError, SandboxStatus};

impl Sandbox {
    /// Publish Pause after its caller confirms suspension of the exact runtime.
    pub fn complete_lifecycle_runtime_suspension(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let at_ms = crate::seconds_from_rfc3339(&at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or_else(invalid_execution)?;
        if self.status != SandboxStatus::Pausing
            || self.runtime.is_none()
            || self.retained_home_recovery().is_none()
            || self.in_flight_operation().is_none_or(|lease| {
                lease.op_kind != MajorOpKind::PauseSandbox
                    || lease.phase != OpExecPhase::Executing
                    || lease.owner_member != holder
                    || lease.op_fence != fence
                    || at_ms >= lease.lease_until_ms
                    || at_ms >= lease.deadline_at_ms
            })
        {
            return Err(invalid_execution());
        }
        let mut next = self.clone();
        next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Paused, at, None)?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    // formal: open — Qualify the original suspended binding, generation, Home and Sandbox status in order. | Runtime binding and retained Home | runtime_history_rules::{suspended_runtime_choice,suspended_runtime_generation,suspended_runtime_home,suspended_runtime_status} check the exact saved values. | sandbox::suspended_runtime::tests::suspension_keeps_exact_runtime_and_home_authority_and_rejects_forged_publication
    pub(super) fn validate_suspended_runtime(&self) -> Result<(), SandboxModelError> {
        let binding = suspended_runtime_choice(
            self.lifecycle.suspended_runtime.as_deref(),
            self.runtime.is_some(),
        )
        .map_err(|()| invalid_execution())?;
        let Some(binding) = binding else {
            return Ok(());
        };
        if !valid_runtime_binding(binding, &binding.bound_at)
            || !suspended_runtime_generation(
                binding.provision_generation,
                self.lifecycle.runtime_generation_high_water,
            )
            || !suspended_runtime_home(
                self.lifecycle
                    .home
                    .as_ref()
                    .map(|home| (home.released, !home.released && home.attachment().is_some())),
            )
            || !suspended_runtime_status(self.status)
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
