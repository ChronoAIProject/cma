//! Lend the owner, the readers, the budget records and the log writer to the settlement in Core Store.

use cma_core_store::stale_turns::settlement::rules::{
    settlement_writer_drop_order, settlement_writer_lock_order, SettlementWriterLock,
};
use cma_core_store::stale_turns::settlement::{
    BudgetReservations, SettlementReaders, SettlementStore, TurnWriter, WriterGuards,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::store::{AgentConversationMutation, SandboxStoreError, StaleTurnSettlement},
    AgentId,
};

use super::{StaleTurnStore, TurnReading};
use crate::store::{
    agent_commands::targeted_control,
    agent_log_segments::conversation::{applied, checkpoint},
    agents, budget, sandboxes, MongoSandboxStore,
};

impl StaleTurnStore {
    // formal: no decision — Bind the open collections to the settlement in Core Store.
    pub(crate) async fn settle(
        &self,
        proof: &StaleTurnSettlement,
        reading: &TurnReading,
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
                publish: |store, scope, proof| {
                    Box::pin(checkpoint::apply_stale_turn(store, proof, scope))
                },
                published: |entries, confirmation| {
                    crate::telemetry::work::published(entries, confirmation)
                },
            },
        }
        .settle(proof, reading)
        .await
    }
}

// formal: blocked — Lock the Agent writer before the conversation platform guard. | Tokio locks and Rust tuple drop | Core Store decision: stale_turns::settlement::rules::settlement_writer_lock_order. The original Agent and mutation select the locks. Also decided by stale_turns::settlement::rules::settlement_writer_drop_order, which puts the platform first in the tuple. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::stale_turn_tests::settlement::stale_turn_seal_loses_to_competing_writers
fn lock_writers<'a>(
    store: &'a MongoSandboxStore,
    agent: &'a AgentId,
    mutation: &'a AgentConversationMutation,
) -> BoxFuture<'a, WriterGuards<'a>> {
    Box::pin(async move {
        let mut writer = None;
        let mut platform = None;
        for lock in settlement_writer_lock_order() {
            match lock {
                SettlementWriterLock::Agent => writer = Some(store.agent_writes.lock(agent).await),
                SettlementWriterLock::Platform => {
                    platform = store.conversation_platform_guard(mutation).await
                }
            }
        }
        let guards: WriterGuards<'a> = Box::new(settlement_writer_drop_order(writer, platform));
        guards
    })
}
