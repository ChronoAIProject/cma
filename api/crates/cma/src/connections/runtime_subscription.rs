use std::sync::Arc;

use cma_connections::{
    CodexSubscriptions, RuntimeSubscriptionAgent, RuntimeSubscriptionLookup,
    RuntimeSubscriptionLookupError, RuntimeSubscriptionSandbox, RuntimeSubscriptions,
};
use layer2_core::{
    account_deletion::AccountStanding,
    profiles::ModelAccess,
    sandbox::store::{AgentStore, SandboxStore},
    AgentId, SandboxId, SubjectId,
};

use crate::store::MongoSandboxStore;

struct RuntimeLookup {
    store: Arc<MongoSandboxStore>,
    standing: Arc<dyn AccountStanding>,
}

#[async_trait::async_trait]
impl RuntimeSubscriptionLookup for RuntimeLookup {
    // formal: blocked — MongoSandboxStore and its storage error are observed here. Connections runtime_subscription_access checks the unchanged owner and runtime fields and the ModelAccess variant. | runtime_subscriptions_refuse_erasing_owner_before_token_custody
    async fn sandbox(
        &self,
        id: &SandboxId,
    ) -> Result<Option<RuntimeSubscriptionSandbox>, RuntimeSubscriptionLookupError> {
        self.store
            .get_sandbox(id)
            .await
            .map_err(|_| RuntimeSubscriptionLookupError)
            .map(|result| {
                result.map(|sandbox| RuntimeSubscriptionSandbox {
                    owner: sandbox.owner,
                    owns_credentials: sandbox.profile.content.model_access
                        == ModelAccess::OwnCredentials,
                    status: sandbox.status,
                    bound_runtime: sandbox.runtime.map(|runtime| runtime.runtime_id),
                })
            })
    }

    // formal: blocked — AccountStanding performs the authoritative async read. Connections runtime_subscription_access checks erasure before runtime binding. | runtime_subscriptions_refuse_erasing_owner_before_token_custody
    async fn owner_is_erasing(
        &self,
        owner: &SubjectId,
    ) -> Result<bool, RuntimeSubscriptionLookupError> {
        self.standing
            .authoritative(owner)
            .await
            .map_err(|_| RuntimeSubscriptionLookupError)
    }

    // formal: blocked — MongoSandboxStore and its storage error are observed here. Connections runtime_token_owner checks the exact Agent owner, Sandbox and canonical lifecycle. | runtime_subscription_reads_tokens_only_for_the_live_bound_owner
    async fn agent(
        &self,
        id: &AgentId,
    ) -> Result<Option<RuntimeSubscriptionAgent>, RuntimeSubscriptionLookupError> {
        self.store
            .get_agent(id)
            .await
            .map_err(|_| RuntimeSubscriptionLookupError)
            .map(|result| {
                result.map(|agent| RuntimeSubscriptionAgent {
                    owner: agent.owner,
                    sandbox: agent.sandbox_id,
                    status: agent.status,
                })
            })
    }
}

// formal: no decision — Wire the existing stores and subscription service into the runtime lookup.
pub(crate) fn runtime_subscriptions(
    store: Arc<MongoSandboxStore>,
    standing: Arc<dyn AccountStanding>,
    subscriptions: Arc<CodexSubscriptions>,
) -> Arc<RuntimeSubscriptions> {
    RuntimeSubscriptions::new(Arc::new(RuntimeLookup { store, standing }), subscriptions)
}
