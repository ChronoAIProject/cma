//! Lend the owner, the readers, the budget records and the log writer to the settlement in Core Store.

use cma_core_store::stale_turns::settlement::{
    BudgetReservations, SettlementReaders, SettlementStore, TurnWriter, WriterGuards,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::store::{AgentConversationMutation, SandboxStoreError, StaleTurnSettlement},
    AgentId,
};

use super::{ProofBudget, StaleTurnStore};
use crate::store::{
    agent_commands::targeted_control,
    agent_log_segments::conversation::checkpoint,
    agent_log_segments::{capture::stale_turn_segment_bytes, conversation::applied},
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
            coordinated: self.store.agent_ownership.is_some(),
            instance: self.store.agent_manager_instance(),
            readers: SettlementReaders {
                agent: agents::read_agent,
                sandbox: sandboxes::read_sandbox,
                requested_stop: targeted_control::matches_requested_stop,
            },
            reservations: BudgetReservations {
                turn_key: budget::turn_key,
                validate: |row, agent, turn, settled| {
                    budget::validate_stale_turn_reservation(row, agent, turn, settled)
                        .map_err(applied)
                },
            },
            writer: TurnWriter {
                store: self.store.as_ref(),
                lock: lock_writers,
                segment_bytes: |store, scope, agent, row, remaining| {
                    Box::pin(stale_turn_segment_bytes(
                        store.logs(),
                        agent,
                        row,
                        remaining,
                        scope,
                    ))
                },
                publish: |store, scope, proof| {
                    Box::pin(checkpoint::apply_stale_turn(store, proof, scope))
                },
                published: |entries, confirmation| {
                    crate::telemetry::work::published(entries, confirmation)
                },
            },
        }
        .settle(proof, budget)
        .await
    }
}

// formal: no decision — Hold the Agent writer, then the platform guard of its conversation.
fn lock_writers<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a AgentId,
    mutation: &'a AgentConversationMutation,
) -> BoxFuture<'a, WriterGuards<'a>> {
    Box::pin(async move {
        let writer = store.agent_writes.lock(agent).await;
        let platform = store.conversation_platform_guard(mutation).await;
        // The platform guard ends first, then the Agent writer.
        let guards: WriterGuards<'a> = Box::new((platform, writer));
        guards
    })
}
