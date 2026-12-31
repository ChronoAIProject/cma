//! Child retirement writes in the transaction that owns the parent seal.
use super::TransactionScope;
use crate::store::{
    agent_log_segments::conversation::RetirementPublication,
    native_retirement_action::{
        batch_close::{settle_owned_agents, OwnedAgentSettlement},
        bulk_batch::RetirementWriteBatch,
    },
    sandbox_transactions::ApplyError,
    MongoSandboxStore,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::Document;

/// The Agent writes of a parent retirement.
pub(in crate::store) trait RetiredAgentScope {
    async fn publish_legacy_retirement(
        &mut self,
        store: &MongoSandboxStore,
        row: &Document,
        retirement: RetirementPublication<'_>,
    ) -> Result<(u64, u64), ApplyError>;

    async fn record_agent_retirement_settlement(
        &mut self,
        store: &MongoSandboxStore,
        next: &Agent,
        lease: &Document,
        fence: u64,
    ) -> Result<(), ApplyError>;

    async fn execute_retirement_batch(
        &mut self,
        store: &MongoSandboxStore,
        batch: RetirementWriteBatch,
    ) -> Result<(), ApplyError>;

    async fn settle_retired_agents_batch(
        &mut self,
        store: &MongoSandboxStore,
        settlements: &[OwnedAgentSettlement],
        at: &str,
    ) -> Result<(), ApplyError>;
}

impl RetiredAgentScope for TransactionScope<'_> {
    async fn publish_legacy_retirement(
        &mut self,
        store: &MongoSandboxStore,
        row: &Document,
        retirement: RetirementPublication<'_>,
    ) -> Result<(u64, u64), ApplyError> {
        crate::store::native_retirement_action::publish_legacy_agent_retirement(
            store,
            self.session(),
            row,
            retirement,
        )
        .await
    }

    async fn record_agent_retirement_settlement(
        &mut self,
        store: &MongoSandboxStore,
        next: &Agent,
        lease: &Document,
        fence: u64,
    ) -> Result<(), ApplyError> {
        crate::store::native_retirement_action::record_agent_retirement_settlement(
            store,
            self.session(),
            next,
            lease,
            fence,
        )
        .await
    }

    async fn execute_retirement_batch(
        &mut self,
        store: &MongoSandboxStore,
        batch: RetirementWriteBatch,
    ) -> Result<(), ApplyError> {
        batch.execute(&store.client, self.session()).await
    }

    async fn settle_retired_agents_batch(
        &mut self,
        store: &MongoSandboxStore,
        settlements: &[OwnedAgentSettlement],
        at: &str,
    ) -> Result<(), ApplyError> {
        settle_owned_agents(store, self.session(), settlements, at, None).await
    }
}
