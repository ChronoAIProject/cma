//! A paused provider object remains durable authority until resumed or deleted.
use super::lifecycle_execution_support::{invalid_execution, valid_runtime_binding};
use super::runtime_history_rules::{
    suspended_runtime_choice, suspended_runtime_generation, suspended_runtime_home, suspended_runtime_status,
};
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

    // formal: blocked — Check the original suspended handle, image, generation and boot before binding. | Sandbox and Runner | Pass the suspended binding and admitted target to image_resumed_binding. | sandbox::suspended_runtime::tests::resumption_requires_same_crd_and_image_but_new_generation_and_process
    pub(super) fn validate_resumed_binding(
        &self,
        binding: &RuntimeBinding,
    ) -> Result<(), SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{image_resumed_binding, PublishedBinding};
        // formal: no decision — Borrow the exact persisted binding.
        fn view(binding: &RuntimeBinding) -> PublishedBinding<'_> {
            PublishedBinding {
                runtime: &binding.runtime_id,
                generation: binding.provision_generation,
                boot: binding.boot_id.as_deref(),
                image: &binding.runtime_version,
                bound_at: &binding.bound_at,
            }
        }
        let previous = self.lifecycle.suspended_runtime.as_deref().map(view);
        let target = previous.and_then(|_| self.admitted_runtime_update_target());
        if !image_resumed_binding(previous, target, view(binding)) {
            return Err(invalid_execution());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "suspended_runtime_tests.rs"]
mod tests;
