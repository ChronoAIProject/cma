use std::sync::Arc;

use layer2_core::{profiles::ModelAccess, AgentId, SandboxId, SubjectId};
use layer3_adapter::{
    hosted::{HostedSubscriptionCredential, HostedSubscriptionSource},
    AdapterError, AgentSlot, RuntimeCredential, RuntimeHandle,
};

use super::ConnectionSandboxStore;

use super::CodexSubscriptions;

pub struct RuntimeSubscriptions {
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    store: Arc<dyn ConnectionSandboxStore>,
    subscriptions: Arc<CodexSubscriptions>,
}

impl RuntimeSubscriptions {
    // formal: no decision — Carry the configured subscription and sandbox dependencies into the runtime adapter.
    pub fn new(
        store: Arc<dyn ConnectionSandboxStore>,
        subscriptions: Arc<CodexSubscriptions>,
    ) -> Arc<Self> {
        Arc::new(Self {
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
            store,
            subscriptions,
        })
    }
    // formal: no decision — Install the supplied standing port on the uniquely owned startup configuration.
    pub fn with_account_standing(
        mut self: Arc<Self>,
        standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("subscription standing configured before sharing")
            .standing = standing;
        self
    }
}

#[async_trait::async_trait]
impl HostedSubscriptionSource for RuntimeSubscriptions {
    // formal: blocked — Await ConnectionSandboxStore, AccountStanding and CodexSubscriptions for the checked runtime and token owner. | runtime_subscriptions_refuse_erasing_owner_before_token_custody
    async fn credential(
        &self,
        sandbox_id: &str,
        runtime: &RuntimeHandle,
        agent: &AgentSlot,
        force_refresh: bool,
        previous_account: Option<&str>,
    ) -> layer3_adapter::Result<HostedSubscriptionCredential> {
        let id = SandboxId(sandbox_id.to_owned());
        if let Some(sandbox) = self
            .store
            .get_sandbox(&id)
            .await
            .map_err(|_| unavailable())?
        {
            use crate::rules::RuntimeSubscriptionAccess;
            let erasing = self
                .standing
                .authoritative(&sandbox.owner)
                .await
                .map_err(|_| unavailable())?;
            match crate::rules::runtime_subscription_access(
                erasing,
                sandbox.profile.content.model_access == ModelAccess::OwnCredentials,
                sandbox.status.as_str(),
                sandbox
                    .runtime
                    .as_ref()
                    .map(|binding| binding.runtime_id.as_str()),
                runtime.as_str(),
            ) {
                RuntimeSubscriptionAccess::Revoked => return Err(AdapterError::AccessRevoked),
                RuntimeSubscriptionAccess::Rejected => return Err(refused()),
                RuntimeSubscriptionAccess::ReadAgent => {}
            }
            let agent = self
                .store
                .get_agent(&AgentId(agent.0.clone()))
                .await
                .map_err(|_| unavailable())?
                .ok_or_else(refused)?;
            let owner = crate::rules::runtime_token_owner(
                agent.owner.as_str(),
                sandbox.owner.as_str(),
                &agent.sandbox_id.0,
                &id.0,
                agent.status.is_live(),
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

// formal: no decision — Construct the fixed subscription refusal.
fn refused() -> AdapterError {
    AdapterError::Rejected("Re-login with Codex subscription to continue".into())
}

// formal: no decision — Construct the fixed subscription availability error.
fn unavailable() -> AdapterError {
    AdapterError::Unavailable("subscription ownership could not be verified".into())
}
