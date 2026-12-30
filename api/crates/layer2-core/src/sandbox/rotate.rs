//! Image-drift selection and identity-preserving rotation bookkeeping.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, SandboxId, SandboxProfileId, SubjectId, WorkspaceId, WorktreeId};
use crate::seconds_from_rfc3339;

use super::{Agent, Sandbox, SandboxCheckpointRef, SandboxModelError, SandboxStatus};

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

pub use super::rotation_records::{SandboxRotationAccounting, SandboxRotationAccountingOutcome, SandboxRotationAgentIdentity, SandboxRotationIdentity};
