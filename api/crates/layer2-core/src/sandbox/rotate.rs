//! Image-drift selection and identity-preserving rotation bookkeeping.

use crate::seconds_from_rfc3339;

use super::{Sandbox, SandboxStatus};

/// Select only a live, bound sandbox whose actual image differs from deployment intent.
pub fn image_rotation_required(sandbox: &Sandbox, expected_runtime_version: &str) -> bool {
    matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused
    ) && !expected_runtime_version.trim().is_empty()
        && sandbox.retained_runtime_binding().is_some_and(|runtime| {
            !runtime.runtime_id.trim().is_empty()
                && !runtime.runtime_version.trim().is_empty()
                && seconds_from_rfc3339(&runtime.bound_at).is_some()
                && runtime.runtime_version != expected_runtime_version
        })
}

pub use cma_sandbox_domain::rotation_records::{
    SandboxRotationAccounting, SandboxRotationAccountingOutcome, SandboxRotationAgentIdentity,
    SandboxRotationIdentity,
};
use cma_sandbox_domain::rotation_records::{SandboxRotationSource, SandboxRotationSourceView};

impl SandboxRotationSource for Sandbox {
    fn rotation_identity_source(&self) -> SandboxRotationSourceView<'_> {
        SandboxRotationSourceView {
            id: &self.id,
            owner: &self.owner,
            profile_id: &self.profile.id,
            profile_revision: self.profile.revision,
            profile_digest: &self.profile.digest,
        }
    }
}
