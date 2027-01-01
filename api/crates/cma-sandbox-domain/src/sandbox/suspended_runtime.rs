//! A paused provider object remains durable authority until resumed or deleted.

use super::{RuntimeBinding, Sandbox, SandboxModelError, SandboxStatus};
use crate::sandbox::ProviderRequest;

pub mod rules;

use rules::{check_resumed_binding, check_suspended_runtime, check_suspension_publication};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Publish Pause after its caller confirms suspension of the exact runtime.
    // formal: core — Validate the Sandbox and its live Pause custody before staging and validating the exact suspended runtime. | sandbox::suspended_runtime::rules::check_suspension_publication
    pub fn complete_lifecycle_runtime_suspension(
        &mut self,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        check_suspension_publication(
            self.status,
            self.runtime.is_some(),
            self.retained_home_recovery().is_some(),
            self.operation_lease(),
            holder,
            fence,
            &at,
        )?;
        let mut next = self.clone();
        next.lifecycle.suspended_runtime = next.runtime.take().map(Box::new);
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Paused, at, None)?;
        next.validate()?;
        *self = next;
        Ok(())
    }

    // formal: core — Pass the retained binding, runtime and Home custody to the check. | sandbox::suspended_runtime::rules::check_suspended_runtime
    pub fn validate_suspended_runtime(&self) -> Result<(), SandboxModelError> {
        check_suspended_runtime(
            self.lifecycle.suspended_runtime.as_deref(),
            self.runtime.is_some(),
            self.lifecycle.runtime_generation_high_water,
            self.lifecycle
                .home
                .as_deref()
                .map(|home| (home.released, home)),
            |home| home.attachment().is_some(),
            self.status,
        )
    }

    // formal: core — Check the proposed binding against its retained predecessor and exact admitted version. | sandbox::suspended_runtime::rules::check_resumed_binding
    pub fn validate_resumed_binding(
        &self,
        binding: &RuntimeBinding,
    ) -> Result<(), SandboxModelError> {
        check_resumed_binding(self.lifecycle.suspended_runtime.as_deref(), binding, || {
            self.admitted_runtime_update_target()
        })
    }
}
