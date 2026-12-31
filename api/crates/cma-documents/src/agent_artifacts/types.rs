use cma_types::{
    resource_access::{
        AccessError, AccessPurpose, ResourceActor, ResourceCapability, ResourceOwner,
        ResourceScope, ResourceTarget,
    },
    AgentId, Caller, SandboxId, WorkspaceId, WorktreeId,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::{AgentArtifactMetadata, ArtifactPageRequest, ArtifactPublication};
use crate::{
    agent_artifact_ancestry::complete_artifact_ancestry,
    agent_artifact_policy::{
        artifact_binding_matches, ArtifactActorView, ArtifactBindingView, ArtifactReplayFields,
        ArtifactReplayObservation,
    },
    agent_artifact_records::{
        decode_stored_artifact, observe_artifact_audit, validate_artifact_metadata,
        ArtifactAuditBinding, ArtifactAuditView, MANAGE_SHARING_CAPABILITY_TAG,
    },
    agent_artifact_requests::InvalidAgentArtifactRequest,
};

pub use crate::agent_artifact_admission::MAX_AGENT_ARTIFACTS;
pub use crate::deliverable_reference::{valid_artifact_id, MAX_ARTIFACT_BYTES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArtifactStoreFailure {
    #[error("resource not found")]
    NotFound,
    #[error("resource authorization changed")]
    Conflict,
    #[error("resource authorization data is inconsistent")]
    Corrupt,
    #[error("resource authorization store is unavailable")]
    Unavailable,
    #[error("resource share capacity reached")]
    Capacity,
    #[error("resource share command is invalid")]
    Invalid,
    #[error("idempotency key was already used for a different share command")]
    IdempotencyConflict,
}

/// The retained ancestry needed to derive an artifact binding.
pub struct ArtifactAncestry<'a> {
    pub sandbox: (&'a SandboxId, &'a str),
    pub agent: Option<(&'a AgentId, &'a str)>,
    pub workspace: Option<(&'a WorkspaceId, &'a str)>,
    pub worktree: Option<ArtifactWorktree<'a>>,
}

pub struct ArtifactWorktree<'a> {
    pub id: &'a WorktreeId,
    pub name: &'a str,
    pub path: &'a str,
    pub branch: &'a str,
    pub base_commit: &'a str,
}

pub trait ArtifactSnapshot: Send + Sync {
    type Error: From<ArtifactStoreFailure>;
    type Fence: Eq;

    fn ancestry(&self) -> ArtifactAncestry<'_>;
    fn scope(&self, target: &ResourceTarget) -> Result<ResourceScope, Self::Error>;
    fn fence(&self) -> Self::Fence;
    fn fence_fields(fence: &Self::Fence) -> (&str, &str, u64);
}

/// A historical audit assertion carried in the stored record.
pub struct ArtifactAuditFields<'a> {
    pub target: &'a ResourceTarget,
    pub owner: &'a ResourceOwner,
    pub actor: &'a ResourceActor,
    pub sandbox_id: &'a SandboxId,
    pub sandbox_created_at: &'a str,
    pub capability: ResourceCapability,
    pub captured_at: &'a str,
}

pub trait ArtifactAudit: Clone + Send + Sync {
    type Error: From<ArtifactStoreFailure>;

    fn fields(&self) -> ArtifactAuditFields<'_>;
    fn validate(&self) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod actor_tests {
    use super::*;
    use crate::agent_artifact_policy::artifact_actor_matches;
    use cma_types::SubjectId;

    #[test]
    fn artifact_replay_retains_the_exact_historical_actor() {
        fn same_actor(left: &ResourceActor, right: &ResourceActor) -> bool {
            artifact_actor_matches(actor_view(left), actor_view(right))
        }
        let api = |delegation: Option<&str>| ResourceActor::Api {
            subject: SubjectId::new("fixture"),
            delegation_id: delegation.map(str::to_owned),
        };
        let original = api(Some("original"));
        assert!(same_actor(&original, &original));
        assert!(!same_actor(&original, &api(Some("different"))));
        assert!(!same_actor(&original, &api(None)));
        assert!(!same_actor(
            &api(None),
            &ResourceActor::Human {
                subject: SubjectId::new("fixture")
            },
        ));
    }
}

/// Resource authority and retained observations supplied by the host service.
#[async_trait::async_trait]
pub trait ArtifactAccess: Send + Sync + 'static {
    type Context: Sync;
    type Authority: Send + Sync;
    type Snapshot: ArtifactSnapshot<Error = Self::StoreError>;
    type Audit: ArtifactAudit<Error = Self::StoreError>;
    type Page: Send;
    type StoreError: From<ArtifactStoreFailure> + From<InvalidAgentArtifactRequest> + Send;
    type Error: From<Self::StoreError> + From<AccessError> + Send;

    fn page(&self, page: AgentArtifactPage) -> Self::Page;
    fn caller<'a>(&self, context: &'a Self::Context) -> &'a Caller;
    fn actor<'a>(&self, context: &'a Self::Context) -> &'a ResourceActor;
    fn valid_principal(&self, context: &Self::Context) -> bool;
    fn snapshot<'a>(&self, authority: &'a Self::Authority) -> &'a Self::Snapshot;
    fn require(
        &self,
        authority: &Self::Authority,
        capability: ResourceCapability,
    ) -> Result<(), AccessError>;
    fn audit(
        &self,
        authority: &Self::Authority,
        actor: &ResourceActor,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Audit, Self::Error>;
    async fn authorize(
        &self,
        context: &Self::Context,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<Self::Authority, Self::Error>;
    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authority, Self::Error>;
    async fn current_read_snapshot(
        &self,
        authority: &Self::Authority,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Snapshot, Self::Error>;
}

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
    // formal: core — Compare both exact typed binding projections. | artifact_binding_matches
    pub(super) fn matches(&self, other: &Self) -> bool {
        artifact_binding_matches(self.view(), other.view())
    }

    // formal: no decision — Borrow each retained ancestry identity, including the owner variant.
    pub(super) fn view(&self) -> ArtifactBindingView<'_> {
        ArtifactBindingView {
            owner: owner_view(&self.owner),
            sandbox: (self.sandbox_id.as_str(), &self.sandbox_created_at),
            workspace: (self.workspace_id.as_str(), &self.workspace_created_at),
            worktree: (self.worktree_id.as_str(), &self.worktree_identity_sha256),
            agent: (self.agent_id.as_str(), &self.agent_created_at),
        }
    }

    // formal: blocked — ArtifactSnapshot::scope supplies current ownership. Serde and SHA-256 encode exact Worktree identity after complete_artifact_ancestry.
    pub fn from_snapshot<S: ArtifactSnapshot>(snapshot: &S) -> Result<Self, S::Error> {
        let lineage = snapshot.ancestry();
        let (agent, workspace, worktree) = complete_artifact_ancestry(
            lineage.agent.as_ref(),
            lineage.workspace.as_ref(),
            lineage.worktree.as_ref(),
        )
        .ok_or(ArtifactStoreFailure::Corrupt)?;
        let target = ResourceTarget::Agent {
            agent_id: agent.0.clone(),
        };
        Ok(Self {
            sandbox_id: lineage.sandbox.0.clone(),
            sandbox_created_at: lineage.sandbox.1.into(),
            workspace_id: workspace.0.clone(),
            workspace_created_at: workspace.1.into(),
            worktree_id: worktree.id.clone(),
            worktree_identity_sha256: digest(
                &serde_json::to_vec(&(
                    worktree.name,
                    worktree.path,
                    worktree.branch,
                    worktree.base_commit,
                ))
                .map_err(|_| ArtifactStoreFailure::Corrupt)?,
            ),
            agent_id: agent.0.clone(),
            agent_created_at: agent.1.into(),
            owner: snapshot.scope(&target)?.owner,
        })
    }
}

// formal: no decision — Project the ResourceOwner variant and borrow its subject.
pub(super) fn owner_view(owner: &ResourceOwner) -> (bool, &str) {
    match owner {
        ResourceOwner::Person { subject } => (false, subject.as_str()),
        ResourceOwner::Organization { subject } => (true, subject.as_str()),
    }
}

// formal: no decision — Project the actor variant and every field it carries.
fn actor_view(actor: &ResourceActor) -> ArtifactActorView<'_> {
    match actor {
        ResourceActor::Human { subject } => ArtifactActorView::Human(subject.as_str()),
        ResourceActor::Api {
            subject,
            delegation_id,
        } => ArtifactActorView::Api(subject.as_str(), delegation_id.as_deref()),
        ResourceActor::Trigger { subject, launch_id } => {
            ArtifactActorView::Trigger(subject.as_str(), launch_id.as_str())
        }
        ResourceActor::Channel {
            bridge_id,
            grant_id,
            platform,
            chat_id,
            sender_id,
        } => ArtifactActorView::Channel([bridge_id, grant_id, platform, chat_id, sender_id]),
    }
}

/// Internal immutable bytes and historical publication evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAgentArtifact<A> {
    pub metadata: AgentArtifactMetadata,
    pub binding: ArtifactBinding,
    pub content_base64: String,
    pub authorization: A,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredAgentArtifactMetadata<A> {
    pub metadata: AgentArtifactMetadata,
    pub binding: ArtifactBinding,
    pub authorization: A,
}

impl<A: ArtifactAudit> StoredAgentArtifact<A> {
    // formal: no decision — Borrow every field used by the replay rule from this single record.
    pub(super) fn replay_observation(&self) -> ArtifactReplayObservation<'_> {
        ArtifactReplayObservation {
            fields: ArtifactReplayFields {
                id: &self.metadata.id,
                name: &self.metadata.name,
                media_type: &self.metadata.media_type,
                content_base64: &self.content_base64,
            },
            binding: self.binding.view(),
            actor: actor_view(self.authorization.fields().actor),
        }
    }

    // formal: no decision — Clone the metadata and exact retained evidence without selecting fields from the content.
    pub fn metadata_record(&self) -> StoredAgentArtifactMetadata<A> {
        StoredAgentArtifactMetadata {
            metadata: self.metadata.clone(),
            binding: self.binding.clone(),
            authorization: self.authorization.clone(),
        }
    }

    // formal: blocked — ArtifactAudit::validate supplies historical evidence. observe_artifact_audit binds the exact retained authority before decode_stored_artifact applies artifact_content_integrity.
    pub fn content(&self) -> Result<Vec<u8>, A::Error> {
        self.authorization.validate()?;
        decode_stored_artifact(
            &self.metadata,
            &self.binding.agent_id,
            &self.content_base64,
            audit_binding(&self.metadata, &self.binding, self.authorization.fields()),
        )
        .map_err(|_| ArtifactStoreFailure::Corrupt.into())
    }
}

impl<A: ArtifactAudit> StoredAgentArtifactMetadata<A> {
    // formal: blocked — ArtifactAudit::validate supplies historical evidence. observe_artifact_audit binds the exact retained authority before validate_artifact_metadata applies artifact_metadata_integrity.
    pub fn validate(&self) -> Result<(), A::Error> {
        self.authorization.validate()?;
        validate_artifact_metadata(
            &self.metadata,
            &self.binding.agent_id,
            audit_binding(&self.metadata, &self.binding, self.authorization.fields()),
        )
        .map_err(|_| ArtifactStoreFailure::Corrupt.into())
    }
}

const _: () = assert!(ResourceCapability::ManageSharing as isize == MANAGE_SHARING_CAPABILITY_TAG);

// formal: core — Project the original target and capability tag before matching the supplied authority. | observe_artifact_audit
fn audit_binding(
    metadata: &AgentArtifactMetadata,
    binding: &ArtifactBinding,
    audit: ArtifactAuditFields<'_>,
) -> ArtifactAuditBinding {
    let target_agent = match audit.target {
        ResourceTarget::Agent { agent_id } => Some(agent_id.as_str()),
        _ => None,
    };
    observe_artifact_audit(
        ArtifactAuditView {
            target_agent,
            owner: owner_view(audit.owner),
            sandbox: (audit.sandbox_id.as_str(), audit.sandbox_created_at),
            captured_at: audit.captured_at,
            capability: audit.capability as isize,
        },
        binding.view(),
        &metadata.created_at,
    )
}

// formal: no decision — Encode the SHA-256 digest supplied by the library.
pub(super) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[async_trait::async_trait]
pub trait AgentArtifactStore<A: ArtifactAccess>: Send + Sync {
    // formal: core — Preserve the lookup error or project metadata only from the returned record. | agent_artifact_records::project_artifact_metadata
    async fn agent_artifact_metadata(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifactMetadata<A::Audit>>, A::StoreError> {
        let observed = self.agent_artifact(binding, id).await;
        crate::agent_artifact_records::project_artifact_metadata(observed, |record| {
            record.metadata_record()
        })
    }

    /// Verify the live publication fence with the immutable insert and its capacity check.
    async fn publish_artifact(
        &self,
        request: &ArtifactPublication<A>,
    ) -> Result<StoredAgentArtifact<A::Audit>, A::Error>;
    /// Ordered limit+1 metadata records for one retained binding. Exclude content.
    async fn agent_artifacts(
        &self,
        binding: &ArtifactBinding,
        page: &ArtifactPageRequest,
    ) -> Result<Vec<StoredAgentArtifactMetadata<A::Audit>>, A::StoreError>;
    async fn agent_artifact(
        &self,
        binding: &ArtifactBinding,
        id: &str,
    ) -> Result<Option<StoredAgentArtifact<A::Audit>>, A::StoreError>;
}

/// The selected items and the original continuation ID.
pub struct AgentArtifactPage {
    pub items: Vec<AgentArtifactMetadata>,
    pub next: Option<String>,
}
