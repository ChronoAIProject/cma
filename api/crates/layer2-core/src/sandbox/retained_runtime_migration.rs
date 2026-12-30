//! Retained runtime migration evidence and original image authority.

use layer3_adapter::HomeVolumeAttachment;
use serde::{Deserialize, Serialize};

use super::{store::RuntimeActivityProof, RuntimeBinding};
use crate::{SandboxId, SandboxProfileId, SubjectId};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeMigrationIdentity {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub revision: u64,
    pub profile_id: SandboxProfileId,
    pub profile_revision: u32,
    pub profile_digest: String,
    pub home: HomeVolumeAttachment,
    pub runtime: Option<RuntimeBinding>,
    pub effective_image: String,
}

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
    pub admission_basis: Option<Box<RuntimeMigrationAdmissionBasis>>,
}

/// A Paused admission still checks every current child, command and session.
/// Running admission additionally carries qualified, complete quiet evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeMigrationClearance {
    Paused,
    Observed { proof: Box<RuntimeActivityProof> },
}

/// Retained in the same aggregate write that starts a manual image update. This is
/// permanent replay authority, not a reusable permission to start future work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeMigrationAdmissionBasis {
    pub authority_id: String,
    pub policy_id: String,
    pub request_key: String,
    pub identity: crate::sandbox::RuntimeMigrationIdentity,
    pub authority_issued_at_ms: i64,
    pub authority_expires_at_ms: i64,
    pub approved_target: String,
    pub source_runtime: Option<RuntimeBinding>,
    pub clearance: RuntimeMigrationClearance,
    pub admitted_at: String,
    pub previous_request_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_admissions: Vec<RuntimeMigrationAdmissionBasis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxRuntimeImageOrigin {
    ManagedDesktop,
    ManagedMachine,
    UserSelected,
}
