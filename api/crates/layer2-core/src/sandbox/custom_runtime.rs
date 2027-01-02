//! Per-Sandbox image authority for explicitly approved custom-family migrations.
use layer3_adapter::HomeVolumeAttachment;
use serde::{Deserialize, Serialize};

use super::{Sandbox, SandboxModelError};
use crate::{SandboxId, SandboxProfileId, SubjectId};

mod admission;
mod recovery;
mod validation;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCustomRuntimeOrigin {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub profile_id: SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: String,
    pub profile_image: String,
    pub home: HomeVolumeAttachment,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCustomRuntimeMigration {
    pub request_key: String,
    pub expected_revision: u64,
    pub expected_image: String,
    pub target_image: String,
    pub origin: SandboxCustomRuntimeOrigin,
}

/// The published pin changes only with verified lifecycle publication. The last
/// request remains after completion so a lost admission ACK cannot enqueue again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxCustomRuntimeState {
    pub effective_image: String,
    pub migration: SandboxCustomRuntimeMigration,
    pub source_generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admission_basis: Option<Box<super::store::RuntimeMigrationAdmissionBasis>>,
}

impl SandboxCustomRuntimeOrigin {
    pub fn capture(sandbox: &Sandbox) -> Result<Self, SandboxModelError> {
        sandbox.validate()?;
        if sandbox.has_managed_runtime_image() {
            return Err(invalid());
        }
        let origin = Self {
            sandbox_id: sandbox.id.clone(),
            owner: sandbox.owner.clone(),
            profile_id: sandbox.profile.id.clone(),
            profile_revision: sandbox.profile.revision,
            profile_digest: sandbox.profile.digest.clone(),
            profile_image: sandbox
                .profile
                .content
                .runtime_image
                .clone()
                .ok_or_else(invalid)?,
            home: sandbox
                .lifecycle
                .home
                .as_ref()
                .and_then(|home| home.attachment())
                .ok_or_else(invalid)?,
        };
        origin.validate_for(sandbox)?;
        Ok(origin)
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
    // formal: blocked — Complete the exact installed image, policy and pending migration. | Sandbox aggregate validation | Use image_publication_target and image_publication_policy before updating the stored request and migration. | sandbox::custom_runtime::tests::custom_runtime_retains_source_until_verified_publication_across_restart
    pub fn complete_runtime_update_publication(
        &mut self,
        at: &str,
    ) -> Result<(), SandboxModelError> {
        use cma_operation_runner::fenced_timeout::image_update_rules::{
            image_publication_policy, image_publication_target,
        };
        let installed = self.runtime.as_ref().map(|binding| binding.runtime_version.as_str());
        let admitted = self.admitted_runtime_update_target().map(|target| (target, target));
        let Some(target) = image_publication_target(admitted, installed).map_err(|_| invalid())? else {
            return Ok(());
        };
        let target = target.to_owned();
        let transition = self.admitted_retained_runtime_transition().map(|transition| {
            (transition.request.journal_recovery, transition.successor_generation)
        });
        let observed = self.lifecycle.retained_startup_policy.as_ref().map(|evidence| (
            evidence.observation.legacy_journal_recovery_enabled,
            evidence.observation.runtime.generation,
            evidence.observation.runtime.boot_id.as_str(),
        ));
        let boot = self.runtime.as_ref().and_then(|binding| binding.boot_id.as_deref());
        if !image_publication_policy(transition, observed, boot) {
            return Err(invalid());
        }
        self.validate_custom_runtime()?;
        let migration = self.lifecycle.custom_runtime.as_mut()
            .filter(|state| state.completed_at.is_none())
            .map(|state| (state.migration.target_image.as_str(),
                (&mut state.effective_image, &mut state.completed_at)));
        if let Some((image, completed)) =
            image_publication_target(migration, Some(&target)).map_err(|_| invalid())?
        {
            *image = target;
            *completed = Some(at.into());
        }
        let request = self.lifecycle.runtime_update.as_mut()
            .and_then(|state| state.request.as_mut());
        if let Some(request) = request {
            image_publication_target(Some((&request.target_version, ())), installed)
                .map_err(|_| invalid())?;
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
