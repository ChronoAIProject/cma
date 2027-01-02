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

// formal: blocked — Lock the Agent writer before the conversation platform guard. | Tokio locks and Rust tuple drop | Core Store decision: stale_turns::settlement::rules::settlement_writer_lock_order. The original Agent and mutation select the locks. Also decided by stale_turns::settlement::rules::settlement_writer_drop_order, which puts the platform first in the tuple. | store::stale_turns::settlement::tests::settlement_keeps_the_agent_writer_while_waiting_for_platform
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{AgentLogKind, AgentStatus};
    use mongodb::options::{ClientOptions, ServerAddress};
    use mongodb::Client;
    use std::task::Poll;

    #[tokio::test]
    async fn settlement_keeps_the_agent_writer_while_waiting_for_platform() {
        let client = Client::with_options(
            ClientOptions::builder()
                .hosts(vec![ServerAddress::Tcp {
                    host: "127.0.0.1".into(),
                    port: Some(1),
                }])
                .build(),
        )
        .unwrap();
        let store = MongoSandboxStore::audit_handles(&client, "settlement_writer_order")
            .with_platform_counter_shards(false);
        let mut next = fixtures::agent();
        let agent = next.id.clone();
        next.status = AgentStatus::Ready;
        next.conversation.runtime_generation = Some(1);
        next.conversation.last_seq = 8;
        next.revision = 2;
        let mutation = AgentConversationMutation {
            settings_fence: None,
            command_claim: None,
            execution_fence: None,
            trigger_execution_fence: None,
            admission_guard: None,
            expected_agent_revision: 1,
            expected_last_seq: 7,
            runtime_generation: 1,
            agent: next,
            appended_at: "2027-01-02T01:00:00Z".into(),
            agent_logs: vec![AgentLogKind::TurnInterrupted { turn_sequence: 7 }],
        };

        let platform = store.platform.writes.lock().await;
        let mut settlement = lock_writers(&store, &agent, &mutation);
        assert!(futures_util::poll!(&mut settlement).is_pending());
        let mut same_writer = Box::pin(store.agent_writes.lock(&agent));
        assert!(futures_util::poll!(&mut same_writer).is_pending());
        let unrelated = AgentId("other-agent".into());
        assert!(futures_util::poll!(Box::pin(store.agent_writes.lock(&unrelated))).is_ready());

        drop(platform);
        let Poll::Ready(guards) = futures_util::poll!(&mut settlement) else {
            panic!("settlement must hold both guards once the platform writer is released");
        };
        let mut next_platform = Box::pin(store.platform.writes.lock());
        assert!(futures_util::poll!(&mut next_platform).is_pending());
        assert!(futures_util::poll!(&mut same_writer).is_pending());
        drop(guards);
        assert!(futures_util::poll!(&mut next_platform).is_ready());
        assert!(futures_util::poll!(&mut same_writer).is_ready());
    }
}
