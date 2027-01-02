//! Connect the artifact service to live resource access and Sandbox storage.

use async_trait::async_trait;
use cma_documents::agent_artifacts::{
    select_artifact_store_failure, AgentArtifactPage, ArtifactAccess, ArtifactAncestry,
    ArtifactAudit, ArtifactAuditFields, ArtifactSnapshot, ArtifactStoreFailure,
    ArtifactStoreFailureCases, ArtifactWorktree,
};

use super::store::Page;
use crate::resource_access::{
    AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceAccessService, ResourceAccessSnapshot, ResourceAccessStoreError, ResourceActor,
    ResourceAuthorizationAudit, ResourceCapability, ResourcePolicyFence, ResourceScope,
    ResourceTarget,
};
use crate::Caller;

pub use cma_documents::agent_artifacts::{
    valid_artifact_id, AgentArtifactMetadata, ArtifactBinding, ArtifactPageRequest,
    PublishAgentArtifact, MAX_AGENT_ARTIFACTS, MAX_ARTIFACT_BYTES, MAX_ARTIFACT_PAGE,
};

pub type AgentArtifactService =
    cma_documents::agent_artifacts::AgentArtifactService<ResourceAccessService>;
pub type ArtifactPublication =
    cma_documents::agent_artifacts::ArtifactPublication<ResourceAccessService>;
pub type StoredAgentArtifact =
    cma_documents::agent_artifacts::StoredAgentArtifact<RetainedArtifactAudit>;
pub type StoredAgentArtifactMetadata =
    cma_documents::agent_artifacts::StoredAgentArtifactMetadata<RetainedArtifactAudit>;

pub use cma_documents::agent_artifacts::AgentArtifactStore;

#[async_trait]
impl ArtifactAccess for ResourceAccessService {
    type Context = CallerContext;
    type Authority = AuthorizedResource;
    type Snapshot = ResourceAccessSnapshot;
    type Audit = RetainedArtifactAudit;
    type Page = Page<AgentArtifactMetadata>;
    type StoreError = ResourceAccessStoreError;
    type Error = ResourceAccessError;

    fn page(&self, page: AgentArtifactPage) -> Self::Page {
        Page {
            items: page.items,
            next: page.next,
        }
    }

    fn caller<'a>(&self, context: &'a CallerContext) -> &'a Caller {
        &context.caller
    }

    fn actor<'a>(&self, context: &'a CallerContext) -> &'a ResourceActor {
        &context.actor
    }

    fn valid_principal(&self, context: &CallerContext) -> bool {
        context.validate_principal()
    }

    fn snapshot<'a>(&self, authority: &'a AuthorizedResource) -> &'a ResourceAccessSnapshot {
        &authority.snapshot
    }

    fn require(
        &self,
        authority: &AuthorizedResource,
        capability: ResourceCapability,
    ) -> Result<(), AccessError> {
        authority.decision.require(capability)
    }

    fn audit(
        &self,
        authority: &AuthorizedResource,
        actor: &ResourceActor,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<RetainedArtifactAudit, ResourceAccessError> {
        authority
            .authorization_audit(actor, target, capability)
            .map(RetainedArtifactAudit)
    }

    async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize(context, credential, target, capability, purpose)
            .await
    }

    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        self.authorize_personal(caller, target, capability).await
    }

    async fn current_read_snapshot(
        &self,
        authority: &AuthorizedResource,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        self.current_read_snapshot(authority, target, capability)
            .await
    }
}

impl ArtifactSnapshot for ResourceAccessSnapshot {
    type Error = ResourceAccessStoreError;
    type Fence = ResourcePolicyFence;

    fn ancestry(&self) -> ArtifactAncestry<'_> {
        let lineage = &self.lineage;
        ArtifactAncestry {
            sandbox: (&lineage.sandbox.id, &lineage.sandbox.created_at),
            agent: lineage
                .agent
                .as_ref()
                .map(|agent| (&agent.id, agent.created_at.as_str())),
            workspace: lineage
                .workspace
                .as_ref()
                .map(|workspace| (&workspace.id, workspace.created_at.as_str())),
            worktree: lineage.worktree.as_ref().map(|worktree| ArtifactWorktree {
                id: &worktree.id,
                name: &worktree.name,
                path: &worktree.path,
                branch: &worktree.branch,
                base_commit: &worktree.base_commit,
            }),
        }
    }

    fn scope(&self, target: &ResourceTarget) -> Result<ResourceScope, ResourceAccessStoreError> {
        self.scope(target)
    }

    fn fence(&self) -> ResourcePolicyFence {
        self.fence()
    }

    // formal: no decision — Borrow the retained fence columns and copy the policy revision.
    fn fence_fields(fence: &ResourcePolicyFence) -> (&str, &str, u64) {
        (
            fence.sandbox_id.as_str(),
            &fence.sandbox_created_at,
            fence.policy_revision,
        )
    }
}

/// Preserve the retained audit's stored shape across the artifact port.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct RetainedArtifactAudit(ResourceAuthorizationAudit);

impl std::ops::Deref for RetainedArtifactAudit {
    type Target = ResourceAuthorizationAudit;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for RetainedArtifactAudit {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl ArtifactAudit for RetainedArtifactAudit {
    type Error = ResourceAccessStoreError;

    fn fields(&self) -> ArtifactAuditFields<'_> {
        ArtifactAuditFields {
            target: &self.target,
            owner: &self.owner,
            actor: &self.actor,
            sandbox_id: &self.sandbox_id,
            sandbox_created_at: &self.sandbox_created_at,
            capability: self.capability,
            captured_at: &self.captured_at,
        }
    }

    fn validate(&self) -> Result<(), ResourceAccessStoreError> {
        self.0
            .validate()
            .map_err(|_| ResourceAccessStoreError::Corrupt)
    }
}

impl From<ArtifactStoreFailure> for ResourceAccessStoreError {
    // formal: core — Preserve the artifact failure category when returning a resource access error. | cma_documents::agent_artifacts::select_artifact_store_failure
    fn from(error: ArtifactStoreFailure) -> Self {
        select_artifact_store_failure(
            error,
            ArtifactStoreFailureCases {
                not_found: Self::NotFound,
                conflict: Self::Conflict,
                corrupt: Self::Corrupt,
                unavailable: Self::Unavailable,
                capacity: Self::Capacity,
                invalid: Self::Invalid,
                idempotency_conflict: Self::IdempotencyConflict,
            },
        )
    }
}

impl From<cma_documents::agent_artifact_requests::InvalidAgentArtifactRequest>
    for ResourceAccessStoreError
{
    fn from(_: cma_documents::agent_artifact_requests::InvalidAgentArtifactRequest) -> Self {
        Self::Invalid
    }
}
