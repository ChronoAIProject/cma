use super::*;
use crate::sandbox::binding::{BindingConversationAuthority, BindingError};
use cma_access::binding::{
    self as access_binding, BindingAccessAuthority, BindingLineage, BindingResources,
};

pub(super) type BindingAuthority =
    dyn BindingAccessAuthority<Proof = BindingConversationAuthority, Error = BindingError>;
use std::sync::Arc;

impl ResourceAccessService {
    pub fn with_bindings(mut self, bindings: Arc<BindingAuthority>) -> Self {
        self.bindings = Some(bindings);
        self
    }

    pub(super) async fn authorize_binding(
        &self,
        context: &CallerContext,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<AuthorizedResource, ResourceAccessError> {
        let grant = access_binding::authorize_binding(
            self,
            self.bindings.as_deref(),
            ResourceAccessStoreError::Unavailable.into(),
            context,
            target,
            capability,
        )
        .await?;
        Ok(AuthorizedResource {
            snapshot: grant.snapshot,
            decision: grant.decision,
            caller: context.caller.clone(),
            binding: Some(grant.proof),
        })
    }

    pub(crate) async fn validate_binding_authority(
        &self,
        authorized: &AuthorizedResource,
    ) -> Result<(), ResourceAccessError> {
        if let Some(proof) = &authorized.binding {
            self.binding_access()?
                .validate(proof)
                .await
                .map_err(ResourceAccessError::from)?;
        }
        Ok(())
    }

    fn binding_access(&self) -> Result<&BindingAuthority, ResourceAccessError> {
        self.bindings
            .as_deref()
            .ok_or_else(|| ResourceAccessStoreError::Unavailable.into())
    }
}

impl AuthorizedResource {
    pub fn binding_authority(&self) -> Option<&BindingConversationAuthority> {
        self.binding.as_ref()
    }

    /// The caller whose authority this snapshot carries.
    #[doc(hidden)]
    pub fn caller(&self) -> &crate::Caller {
        &self.caller
    }
}

impl From<BindingError> for ResourceAccessError {
    fn from(error: BindingError) -> Self {
        match error {
            BindingError::NotFound | BindingError::Forbidden => AccessError::NotFound.into(),
            BindingError::Conflict
            | BindingError::ResetRefused(_)
            | BindingError::SkillVersionUpdateUnsupported { .. }
            | BindingError::ReconfigurationUnsupported => ResourceAccessStoreError::Conflict.into(),
            BindingError::Corrupt(_) | BindingError::InvalidRequest(_) => {
                ResourceAccessStoreError::Corrupt.into()
            }
            BindingError::AdmissionPaused
            | BindingError::GlobalCapacityReached
            | BindingError::Unavailable(_)
            | BindingError::ResourcesUnavailable => ResourceAccessStoreError::Unavailable.into(),
        }
    }
}

#[async_trait::async_trait]
impl BindingResources for ResourceAccessService {
    type Proof = BindingConversationAuthority;
    type Error = ResourceAccessError;
    type Snapshot = ResourceAccessSnapshot;

    async fn read_binding_snapshot(
        &self,
        target: &ResourceTarget,
    ) -> Result<Self::Snapshot, Self::Error> {
        self.store
            .resource_access_snapshot(target)
            .await
            .map_err(Into::into)
    }

    fn matches_binding(
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
        proof: &Self::Proof,
    ) -> Result<bool, Self::Error> {
        let lineage = &snapshot.lineage;
        let (Some(agent), Some(workspace), Some(worktree)) =
            (&lineage.agent, &lineage.workspace, &lineage.worktree)
        else {
            return Err(ResourceAccessStoreError::Corrupt.into());
        };
        Ok(access_binding::same_lineage(
            BindingLineage {
                owner: &snapshot.scope(target)?.owner,
                sandbox: &lineage.sandbox.id,
                workspace: &workspace.id,
                worktree: &worktree.id,
                agent: &agent.id,
                agent_owner: &agent.owner,
            },
            BindingLineage {
                owner: &proof.binding.resource_owner(),
                sandbox: &proof.binding.sandbox_id,
                workspace: &proof.binding.workspace_id,
                worktree: &proof.conversation.worktree_id,
                agent: &proof.conversation.agent_id,
                agent_owner: &proof.binding.owner,
            },
        ))
    }

    fn binding_identity(proof: &Self::Proof) -> (&str, u64) {
        (&proof.binding.binding_id, proof.binding.generation)
    }

    async fn require_binding_owner(
        &self,
        snapshot: &Self::Snapshot,
        target: &ResourceTarget,
    ) -> Result<(), Self::Error> {
        self.require_owner_available(&snapshot.scope(target)?.owner, false)
            .await
    }
}
