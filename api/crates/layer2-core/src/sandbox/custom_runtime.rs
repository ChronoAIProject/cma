//! Per-Sandbox image authority for explicitly approved custom-family migrations.

use super::{Sandbox, SandboxModelError};

mod admission;
mod recovery;
mod validation;

use cma_sandbox_domain::retained_runtime_migration::{
    RuntimeMigrationSource, RuntimeMigrationSourceView,
};
use layer3_adapter::agent_sandbox::NativePoolClaimRequest;

pub type SandboxCustomRuntimeOrigin =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeOrigin<
        NativePoolClaimRequest,
    >;
pub type SandboxCustomRuntimeMigration =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeMigration<
        NativePoolClaimRequest,
    >;
pub type SandboxCustomRuntimeState =
    cma_sandbox_domain::retained_runtime_migration::SandboxCustomRuntimeState<
        NativePoolClaimRequest,
    >;

impl RuntimeMigrationSource<NativePoolClaimRequest> for Sandbox {
    fn validate_migration_source(&self) -> Result<(), SandboxModelError> {
        self.validate()
    }

    fn migration_source(&self) -> RuntimeMigrationSourceView<'_, NativePoolClaimRequest> {
        RuntimeMigrationSourceView {
            id: &self.id,
            owner: &self.owner,
            revision: self.revision,
            profile: &self.profile,
            home: self.lifecycle.home.as_deref(),
            runtime: self.retained_runtime_binding(),
            effective_custom_image: self.effective_custom_runtime_image(),
            managed_image: self.has_managed_runtime_image(),
        }
    }
}

impl Sandbox {
    /// Callers handling persisted data must validate before using this fallback.
    /// A migration never rewrites the immutable profile's original custom pin.
    pub fn effective_custom_runtime_image(&self) -> Option<&str> {
        if self.has_managed_desktop_image() {
            return None;
        }
        self.lifecycle
            .custom_runtime
            .as_ref()
            .map(|state| state.effective_image.as_str())
            .or(self.profile.content.runtime_image.as_deref())
    }

    /// Source inspection uses the old image until the successor binding exists.
    /// The bound successor can be inspected before its final publication without
    /// changing the permanent pin or treating a queued target as source authority.
    pub fn custom_runtime_image_for_binding(&self) -> Result<Option<&str>, SandboxModelError> {
        self.validate_custom_runtime()?;
        if self.has_managed_desktop_image() {
            return Ok(self
                .retained_runtime_binding()
                .map(|binding| binding.runtime_version.as_str())
                .or_else(|| self.trigger_machine_image())
                .or(self.profile.content.runtime_image.as_deref()));
        }
        let Some(state) = self.lifecycle.custom_runtime.as_ref() else {
            return Ok(self.profile.content.runtime_image.as_deref());
        };
        Ok(Some(
            self.retained_runtime_binding()
                .map(|binding| binding.runtime_version.as_str())
                .unwrap_or(&state.effective_image),
        ))
    }

    pub(super) fn validate_custom_rotation(&self, target: &str) -> Result<(), SandboxModelError> {
        if self.has_managed_runtime_image() {
            return Ok(());
        }
        self.validate_custom_runtime()?;
        let state = self.lifecycle.custom_runtime.as_ref().ok_or_else(invalid)?;
        if state.completed_at.is_some() || state.migration.target_image != target {
            return Err(invalid());
        }
        Ok(())
    }

    /// Complete the request after binding the verified target and before leaving Rotating.
    #[doc(hidden)]
    pub fn complete_runtime_update_publication(
        &mut self,
        at: &str,
    ) -> Result<(), SandboxModelError> {
        let Some(target) = self.admitted_runtime_update_target().map(str::to_owned) else {
            return Ok(());
        };
        if self
            .runtime
            .as_ref()
            .is_none_or(|binding| binding.runtime_version != target)
        {
            return Err(invalid());
        }
        if let Some(transition) = self.admitted_retained_runtime_transition() {
            let matching = self
                .lifecycle
                .retained_startup_policy
                .as_ref()
                .zip(self.runtime.as_ref())
                .is_some_and(|(evidence, binding)| {
                    evidence.observation.legacy_journal_recovery_enabled
                        == transition.request.journal_recovery
                        && evidence.observation.runtime.generation
                            == transition.successor_generation
                        && binding.boot_id.as_deref()
                            == Some(evidence.observation.runtime.boot_id.as_str())
                });
            if !matching {
                return Err(invalid());
            }
        }
        self.validate_custom_runtime()?;
        if let Some(state) = self
            .lifecycle
            .custom_runtime
            .as_mut()
            .filter(|state| state.completed_at.is_none())
        {
            if state.migration.target_image != target {
                return Err(invalid());
            }
            state.effective_image = target;
            state.completed_at = Some(at.into());
        }
        if let Some(request) = self
            .lifecycle
            .runtime_update
            .as_mut()
            .and_then(|state| state.request.as_mut())
        {
            if self
                .runtime
                .as_ref()
                .is_none_or(|binding| binding.runtime_version != request.target_version)
            {
                return Err(invalid());
            }
            request.completed_at = Some(at.into());
            request.failure = None;
        }
        Ok(())
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.custom_runtime")
}

#[cfg(test)]
mod recovery_tests;
#[cfg(test)]
mod refusal_tests;
#[cfg(test)]
pub(in crate::sandbox) mod test_support;
#[cfg(test)]
mod tests;
