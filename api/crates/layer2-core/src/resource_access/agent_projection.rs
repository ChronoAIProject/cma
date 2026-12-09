//! Owner-only proof for a refusal when a retained Agent's Sandbox is absent.
use super::*;
use crate::{Caller, RuntimeCapability};
use futures_util::future::BoxFuture;

pub(super) struct AgentProjectionOwner<'a> {
    pub caller: &'a Caller,
    pub context: Option<&'a CallerContext>,
    pub capability: ResourceCapability,
    pub runtime: RuntimeCapability,
}

impl AgentProjectionOwner<'_> {
    fn eligible(&self) -> bool {
        self.caller
            .authorization
            .allows(crate::Capability::UseOwnSandboxes)
            && self.context.is_none_or(|context| {
                matches!(
                    context.credential_source,
                    CredentialSource::Retained
                        | CredentialSource::Independent { .. }
                        | CredentialSource::IdentityProxy { .. }
                        | CredentialSource::RequestBoundRead { .. }
                ) && context.actor.ordinary_subject() == Some(&self.caller.subject)
                    && context.validate_principal()
                    && context
                        .credential_deadline()
                        .is_none_or(|deadline| deadline > tokio::time::Instant::now())
            })
    }
}

impl ResourceAccessService {
    pub(super) fn opening_snapshot<'a>(
        &'a self,
        target: &'a ResourceTarget,
        owner: Option<AgentProjectionOwner<'a>>,
    ) -> BoxFuture<'a, Result<ResourceAccessSnapshot, ResourceAccessError>> {
        // Keep the opening snapshot out of the resource authorization poll frame.
        Box::pin(async move {
            let Some(owner) = owner.filter(AgentProjectionOwner::eligible) else {
                return Ok(self.read_snapshot(target).await?);
            };
            let agent = match self.store.agent_projection_snapshot(target).await {
                Err(ResourceAccessStoreError::AgentSandboxAbsent(agent)) => agent,
                other => return Ok(other?),
            };
            if !matches!(target, ResourceTarget::Agent { agent_id } if agent.id == *agent_id)
                || !AccessDecision::personal(owner.caller, &agent.owner).allows(owner.capability)
                || agent.capabilities.require([owner.runtime]).is_err()
            {
                return Err(ResourceAccessStoreError::Corrupt.into());
            }
            match self.store.confirm_agent_projection_orphan(&agent).await {
                Ok(true) => {}
                Ok(false)
                | Err(ResourceAccessStoreError::Conflict | ResourceAccessStoreError::NotFound) => {
                    // A repaired parent or different child requires ordinary authorization.
                    // This strict pass cannot issue the owner-only refusal.
                    return self
                        .store
                        .agent_projection_snapshot(target)
                        .await
                        .map_err(|error| {
                            match error {
                                ResourceAccessStoreError::AgentSandboxAbsent(_) => {
                                    ResourceAccessStoreError::Conflict
                                }
                                other => other,
                            }
                            .into()
                        });
                }
                Err(error) => return Err(error.into()),
            }
            if owner.context.is_some() {
                if let Some(policy) = &self.execution {
                    policy
                        .require_active()
                        .await
                        .map_err(super::execution::access_error)?;
                }
            }
            self.require_account_available(&owner.caller.subject, true)
                .await?;
            if !owner.eligible() {
                return Err(AccessError::NotFound.into());
            }
            Err(ResourceAccessError::OwnerAgentSandboxMissing)
        })
    }
}
