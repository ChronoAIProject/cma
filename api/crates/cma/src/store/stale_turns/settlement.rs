//! Lend the owner, the readers, the budget records and the log writer to the settlement in Core Store.

use cma_core_store::agent_log_segments::{
    transaction_scope::TransactionScope, TransactionLogError,
};
use cma_core_store::stale_turns::settlement::{SettlementPort, SettlementStore};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::AdmittedAgentCommand,
        store::{AgentConversationMutation, SandboxStoreError, StaleTurnSettlement},
        Agent, AgentLogEntry, Sandbox,
    },
    AgentId,
};
use mongodb::bson::Document;
use tokio::sync::{MutexGuard, OwnedMutexGuard};

use super::{ProofBudget, StaleTurnStore};
use crate::store::{
    agent_commands::targeted_control,
    agent_conversation_store::ApplyError,
    agent_log_segments::{
        capture::stale_turn_segment_bytes, conversation::checkpoint::apply_stale_turn,
    },
    agents, budget, sandboxes, MongoSandboxStore,
};

impl StaleTurnStore {
    // formal: no decision — Bind the open collections to the settlement in Core Store.
    pub(crate) async fn settle(
        &self,
        proof: &StaleTurnSettlement,
        budget: &mut ProofBudget,
    ) -> Result<(), SandboxStoreError> {
        SettlementStore {
            client: &self.store.client,
            sandboxes: &self.store.sandboxes,
            agents: &self.store.agents,
            agent_commands: &self.store.agent_commands,
            agent_log: &self.store.agent_log,
            model_budget: &self.store.model_budget,
            port: self.store.as_ref(),
        }
        .settle(proof, budget)
        .await
    }
}

impl SettlementPort for MongoSandboxStore {
    /// The platform guard ends first, then the Agent writer.
    type WriterGuards<'a> = (Option<MutexGuard<'a, ()>>, OwnedMutexGuard<()>);

    fn coordinates_agents(&self) -> bool {
        self.agent_ownership.is_some()
    }

    fn instance(&self) -> Option<&str> {
        self.agent_manager_instance()
    }

    fn lock_writers<'a>(
        &'a self,
        agent: &'a AgentId,
        mutation: &'a AgentConversationMutation,
    ) -> BoxFuture<'a, Self::WriterGuards<'a>> {
        Box::pin(async move {
            let writer = self.agent_writes.lock(agent).await;
            let platform = self.conversation_platform_guard(mutation).await;
            (platform, writer)
        })
    }

    fn read_agent(document: &Document) -> Result<Agent, SandboxStoreError> {
        agents::read_agent(document)
    }

    fn read_sandbox(document: &Document) -> Result<Sandbox, SandboxStoreError> {
        sandboxes::read_sandbox(document)
    }

    fn matches_requested_stop(
        row: &Document,
        agent: &Agent,
        source: &AdmittedAgentCommand,
        stop: &AgentCommandId,
    ) -> bool {
        targeted_control::matches_requested_stop(row, agent, source, stop)
    }

    fn turn_key(agent: &Agent, turn: u64) -> String {
        budget::turn_key(agent, turn)
    }

    fn validate_reservation(
        row: &Document,
        agent: &Agent,
        turn: u64,
        settled: bool,
    ) -> Result<(), TransactionLogError> {
        budget::validate_stale_turn_reservation(row, agent, turn, settled).map_err(log_error)
    }

    fn segment_bytes<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        agent: &'a AgentId,
        row: &'a Document,
        remaining: i64,
    ) -> BoxFuture<'a, Result<i64, TransactionLogError>> {
        Box::pin(stale_turn_segment_bytes(self, agent, row, remaining, scope))
    }

    fn publish<'a>(
        &'a self,
        scope: &'a mut TransactionScope<'_>,
        proof: &'a StaleTurnSettlement,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async move {
            apply_stale_turn(self, proof, scope)
                .await
                .map_err(log_error)
        })
    }

    fn published(entries: &[AgentLogEntry], confirmation: &'static str) {
        crate::telemetry::work::published(entries, confirmation);
    }
}

fn log_error(error: ApplyError) -> TransactionLogError {
    match error {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    }
}
