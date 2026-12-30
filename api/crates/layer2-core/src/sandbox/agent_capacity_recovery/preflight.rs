//! Connect authorized recovery preflight to the retained aggregate snapshot.

use super::CapacityRecoveryContext;
use crate::resource_access::{
    AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError, ResourceAccessService,
    ResourceAccessSnapshot, ResourceAccessStoreError, ResourceCapability, ResourceTarget,
};
use crate::Caller;

pub use cma_access::preflight::CapacityRecoveryPreflight;
use cma_access::preflight::PreflightAccess;
pub type CapacityRecoveryPreflightService =
    cma_access::preflight::CapacityRecoveryPreflightService<ResourceAccessService>;

#[async_trait::async_trait]
impl PreflightAccess for ResourceAccessService {
    type Authorized = AuthorizedResource;
    type Evidence = ResourceAccessSnapshot;
    type Error = ResourceAccessError;

    async fn authorize_personal(
        &self,
        caller: &Caller,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Authorized, Self::Error> {
        self.authorize_personal(caller, target, capability).await
    }

    async fn authorize(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        target: &ResourceTarget,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<Self::Authorized, Self::Error> {
        self.authorize(context, credential, target, capability, purpose)
            .await
    }

    async fn current_evidence(
        &self,
        authorized: &Self::Authorized,
        target: &ResourceTarget,
        capability: ResourceCapability,
    ) -> Result<Self::Evidence, Self::Error> {
        self.current_read_snapshot(authorized, target, capability)
            .await
    }

    fn classify(evidence: Self::Evidence) -> Result<CapacityRecoveryPreflight, Self::Error> {
        let lineage = evidence.lineage;
        let context = CapacityRecoveryContext {
            agent: lineage
                .agent
                .as_ref()
                .ok_or(ResourceAccessStoreError::Corrupt)?,
            sandbox: &lineage.sandbox,
            workspace: lineage
                .workspace
                .as_ref()
                .ok_or(ResourceAccessStoreError::Corrupt)?,
            worktree: lineage
                .worktree
                .as_ref()
                .ok_or(ResourceAccessStoreError::Corrupt)?,
        };
        let now = crate::now_rfc3339();
        Ok(CapacityRecoveryPreflight {
            agent_id: context.agent.id.clone(),
            disposition: context.classify(&now),
            observed_revision: context.agent.revision,
            through_seq: context.agent.conversation.last_seq,
            evaluated_at: now,
        })
    }

    fn require(
        authorized: &Self::Authorized,
        capability: ResourceCapability,
    ) -> Result<(), Self::Error> {
        authorized.decision.require(capability).map_err(Into::into)
    }
}
