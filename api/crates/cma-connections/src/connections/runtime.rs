use std::sync::Arc;

use cma_sandbox_adapter::{
    hosted::{HostedSubscriptionCredential, HostedSubscriptionSource},
    AdapterError, AgentSlot, RuntimeCredential, RuntimeHandle,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_types::{AgentId, SandboxId, SubjectId};

use super::CodexSubscriptions;

/// Sandbox facts needed to resolve a hosted subscription credential.
pub struct RuntimeSubscriptionSandbox {
    pub owner: SubjectId,
    pub owns_credentials: bool,
    pub status: SandboxStatus,
    pub bound_runtime: Option<String>,
}

/// Agent facts that bind the token owner to the requested runtime's Sandbox.
pub struct RuntimeSubscriptionAgent {
    pub owner: SubjectId,
    pub sandbox: SandboxId,
    pub live: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct RuntimeSubscriptionLookupError;

/// Read the requested records and authoritative owner standing.
#[async_trait::async_trait]
pub trait RuntimeSubscriptionLookup: Send + Sync {
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<RuntimeSubscriptionSandbox>, RuntimeSubscriptionLookupError>;

    async fn owner_is_erasing(
        &self,
        owner: &SubjectId,
    ) -> Result<bool, RuntimeSubscriptionLookupError>;

    async fn agent(
        &self,
        id: &AgentId,
    ) -> Result<Option<RuntimeSubscriptionAgent>, RuntimeSubscriptionLookupError>;
}

pub struct RuntimeSubscriptions {
    lookup: Arc<dyn RuntimeSubscriptionLookup>,
    subscriptions: Arc<CodexSubscriptions>,
}

impl RuntimeSubscriptions {
    // formal: no decision — Carry the supplied runtime lookup and subscription service.
    pub fn new(
        lookup: Arc<dyn RuntimeSubscriptionLookup>,
        subscriptions: Arc<CodexSubscriptions>,
    ) -> Arc<Self> {
        Arc::new(Self {
            lookup,
            subscriptions,
        })
    }
}

#[async_trait::async_trait]
impl HostedSubscriptionSource for RuntimeSubscriptions {
    // formal: blocked — Async lookup and subscription reads supply observations to the checked runtime and token owner rules. | runtime_subscription_checks_account_before_runtime_and_tokens
    async fn credential(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        agent: &AgentSlot,
        force_refresh: bool,
        previous_account: Option<&str>,
    ) -> cma_sandbox_adapter::Result<HostedSubscriptionCredential> {
        let id = SandboxId(sandbox_id.to_owned());
        if let Some(sandbox) = self.lookup.sandbox(&id).await.map_err(|_| unavailable())? {
            use crate::rules::RuntimeSubscriptionAccess;
            let erasing = self
                .lookup
                .owner_is_erasing(&sandbox.owner)
                .await
                .map_err(|_| unavailable())?;
            match crate::rules::runtime_subscription_access(
                erasing,
                sandbox.owns_credentials,
                sandbox.status.as_str(),
                sandbox.bound_runtime.as_deref(),
                runtime.as_str(),
            ) {
                RuntimeSubscriptionAccess::Revoked => return Err(AdapterError::AccessRevoked),
                RuntimeSubscriptionAccess::Rejected => return Err(refused()),
                RuntimeSubscriptionAccess::ReadAgent => {}
            }
            let agent = self
                .lookup
                .agent(&AgentId(agent.0.clone()))
                .await
                .map_err(|_| unavailable())?
                .ok_or_else(refused)?;
            let owner = crate::rules::runtime_token_owner(
                agent.owner.as_str(),
                sandbox.owner.as_str(),
                agent.sandbox.as_str(),
                id.as_str(),
                agent.live,
            )
            .map(SubjectId::new)
            .ok_or_else(refused)?;
            let tokens = self
                .subscriptions
                .tokens(&owner, force_refresh, previous_account)
                .await
                .map_err(|_| refused())?;
            return Ok(HostedSubscriptionCredential::Connected {
                access_token: RuntimeCredential::new(tokens.access_token.expose()),
                account_id: tokens.account_id,
                plan_type: tokens.plan_type,
            });
        }
        // Only a live Sandbox holds a subscription; retired warm reservations never do.
        Err(refused())
    }
}

fn refused() -> AdapterError {
    AdapterError::Rejected("Re-login with Codex subscription to continue".into())
}

fn unavailable() -> AdapterError {
    AdapterError::Unavailable("subscription ownership could not be verified".into())
}
