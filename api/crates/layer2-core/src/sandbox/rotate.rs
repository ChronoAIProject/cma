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
