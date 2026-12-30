use cma_documents::agent_artifact_ancestry::complete_artifact_ancestry;
use cma_documents::agent_artifact_records::{
    decode_stored_artifact, validate_artifact_metadata, ArtifactAuditBinding,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{AgentArtifactMetadata, ArtifactPageRequest};
use crate::resource_access::{
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceAuthorizationAudit,
    ResourceCapability, ResourceOwner, ResourceTarget,
};
use crate::{AgentId, SandboxId, WorkspaceId, WorktreeId};

pub use cma_documents::agent_artifact_admission::MAX_AGENT_ARTIFACTS;
pub use cma_documents::deliverable_reference::{valid_artifact_id, MAX_ARTIFACT_BYTES};

/// Immutable retained ancestry. A recycled Agent or changed root identity must
/// never inherit the previous resource's published objects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArtifactBinding {
    pub sandbox_id: SandboxId,
    pub sandbox_created_at: String,
    pub workspace_id: WorkspaceId,
    pub workspace_created_at: String,
    pub worktree_id: WorktreeId,
    pub worktree_identity_sha256: String,
    pub agent_id: AgentId,
    pub agent_created_at: String,
    pub owner: ResourceOwner,
}
impl ArtifactBinding {
    // formal: blocked — ResourceAccessSnapshot::scope, Serde and SHA-256 supply owner and Worktree observations. Documents requires all original ancestry before those observations.
    pub fn from_snapshot(
        snapshot: &ResourceAccessSnapshot,
    ) -> Result<Self, ResourceAccessStoreError> {
        let lineage = &snapshot.lineage;
        let (agent, workspace, worktree) = complete_artifact_ancestry(
            lineage.agent.as_ref(),
            lineage.workspace.as_ref(),
            lineage.worktree.as_ref(),
        )
        .ok_or(ResourceAccessStoreError::Corrupt)?;
        let target = ResourceTarget::Agent {
            agent_id: agent.id.clone(),
        };
        Ok(Self {
            sandbox_id: lineage.sandbox.id.clone(),
            sandbox_created_at: lineage.sandbox.created_at.clone(),
            workspace_id: workspace.id.clone(),
            workspace_created_at: workspace.created_at.clone(),
            worktree_id: worktree.id.clone(),
            worktree_identity_sha256: digest(
                &serde_json::to_vec(&(
                    &worktree.name,
                    &worktree.path,
                    &worktree.branch,
                    &worktree.base_commit,
                ))
                .map_err(|_| ResourceAccessStoreError::Corrupt)?,
            ),
            agent_id: agent.id.clone(),
            agent_created_at: agent.created_at.clone(),
            owner: snapshot.scope(&target)?.owner,
        })
    }
}

/// Internal immutable bytes and historical publication evidence. Only metadata
/// and the separately authorized byte download are public projections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAgentArtifact {
    pub metadata: AgentArtifactMetadata,
    pub binding: ArtifactBinding,
    pub content_base64: String,
    pub authorization: ResourceAuthorizationAudit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAgentArtifactMetadata {
    pub metadata: AgentArtifactMetadata,
    pub binding: ArtifactBinding,
    pub authorization: ResourceAuthorizationAudit,
}

impl StoredAgentArtifact {
    pub fn metadata_record(&self) -> StoredAgentArtifactMetadata {
        StoredAgentArtifactMetadata {
            metadata: self.metadata.clone(),
            binding: self.binding.clone(),
            authorization: self.authorization.clone(),
        }
    }

    // formal: blocked — The Layer 2 audit validator supplies structured publication evidence. Documents decodes and checks the bytes against the retained record.
    pub fn content(&self) -> Result<Vec<u8>, ResourceAccessStoreError> {
        self.authorization.validate()?;
        decode_stored_artifact(
            &self.metadata,
            &self.binding.agent_id,
            &self.content_base64,
            audit_binding(&self.metadata, &self.binding, &self.authorization),
        )
        .map_err(|_| ResourceAccessStoreError::Corrupt)
    }
}

impl StoredAgentArtifactMetadata {
    // formal: blocked — The Layer 2 audit validator supplies structured publication evidence. Documents checks the resulting binding and metadata.
    pub fn validate(&self) -> Result<(), ResourceAccessStoreError> {
        self.authorization.validate()?;
        validate_artifact_metadata(
            &self.metadata,
            &self.binding.agent_id,
            audit_binding(&self.metadata, &self.binding, &self.authorization),
        )
        .map_err(|_| ResourceAccessStoreError::Corrupt)
    }
}

// formal: blocked — The Layer 2 authorization audit supplies target, owner, Sandbox and capture observations. Documents requires every observed comparison to hold.
fn audit_binding(
    metadata: &AgentArtifactMetadata,
    binding: &ArtifactBinding,
    authorization: &ResourceAuthorizationAudit,
) -> ArtifactAuditBinding {
    ArtifactAuditBinding {
        agent_matches: matches!(&authorization.target, ResourceTarget::Agent { agent_id } if agent_id == &binding.agent_id),
        owner_matches: authorization.owner == binding.owner,
        sandbox_matches: authorization.sandbox_id == binding.sandbox_id,
        sandbox_created_at_matches: authorization.sandbox_created_at == binding.sandbox_created_at,
        manages_sharing: authorization.capability == ResourceCapability::ManageSharing,
        captured_at_matches: authorization.captured_at == metadata.created_at,
    }
}

pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[async_trait::async_trait]
pub trait AgentArtifactStore: Send + Sync {
    async fn agent_artifact_metadata(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifactMetadata>, ResourceAccessStoreError> {
        Ok(self
            .agent_artifact(binding, id)
            .await?
            .map(|record| record.metadata_record()))
    }

    /// Verify the opaque live publication fence in the same transaction as the
    /// immutable insert and capacity check. Replays also require current access.
    async fn publish_artifact(
        &self,
        request: &super::ArtifactPublication,
    ) -> Result<StoredAgentArtifact, crate::resource_access::ResourceAccessError>;
    /// Ordered limit+1 metadata records for one retained Agent binding.
    /// Project out content at storage: list requests must never fetch or decode it.
    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata>, ResourceAccessStoreError>;
    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact>, ResourceAccessStoreError>;
}
