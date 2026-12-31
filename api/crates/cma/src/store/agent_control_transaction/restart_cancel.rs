//! Give the rollback of an unfinished Restart this store's transaction, events and ownership.
use crate::{
    sandbox::{
        agent_process_proof::DurableAgentControlReceipt, worker::fenced_timeout::RollbackCause,
    },
    store::{
        agent_control_attempt::{Stage, APPEND_EVENT, FENCE_EFFECT},
        agent_control_lineage::READERS,
        agent_control_receipt::stop_parts,
        MongoSandboxStore,
    },
};
use cma_core_store::{
    agent_control_transaction::restart_rollback::{reservation, RollbackSteps, StoppedRestart},
    guarded::TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentStopReceipt, SandboxStoreError},
    Agent,
};
use mongodb::bson::Document;

pub(super) use cma_core_store::agent_control_transaction::restart_rollback::preserve_closed_stop;
pub(in crate::store) use cma_core_store::agent_restart_work::TEARDOWN_FIELD as TEARDOWN;

const ROLLBACK_STEPS: RollbackSteps<MongoSandboxStore> = RollbackSteps {
    readers: READERS,
    append_event: APPEND_EVENT,
    fence_effect: FENCE_EFFECT,
};

/// Qualify the zero-process receipt issued at the higher rollback authority.
pub(in crate::store) fn read_rollback_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<(AgentStopReceipt, DurableAgentControlReceipt)>, SandboxStoreError> {
    cma_core_store::agent_stop_evidence::read_rollback_stop_evidence(row, agent, stop_parts)
}

impl MongoSandboxStore {
    pub(crate) async fn reserve_scoped_restart_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<RollbackCause>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        self.reserve_scoped_restart_rollback_lease(agent, lease, cause)
            .await
            .map(|(outcome, _)| outcome)
    }

    pub(crate) async fn reserve_scoped_restart_rollback_lease(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<RollbackCause>,
    ) -> Result<(TransitionOutcome, Option<ActiveOpLease>), SandboxStoreError> {
        let planned = reservation::plan(self.core(), agent, lease, cause).await?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartRollbackReserve,
                (self, &planned),
                |&(store, planned), scope| {
                    Box::pin(planned.reserve((store, store.core()), FENCE_EFFECT, scope))
                },
            )
            .await?;
        planned.finish(self.core(), completion).await
    }

    pub(crate) async fn finish_scoped_restart_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        at: &str,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let rollback = StoppedRestart {
            agent,
            lease,
            receipt: acknowledgement,
            parts: stop_parts,
            completed_at: at,
        }
        .admitted()?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartRollbackSettle,
                (self, &rollback),
                |&(store, rollback), scope| {
                    Box::pin(rollback.settle((store, store.core()), &ROLLBACK_STEPS, scope))
                },
            )
            .await?;
        rollback.finish(self.core(), completion).await
    }
}
