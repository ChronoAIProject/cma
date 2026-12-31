//! Give the settlement of an owner Stop this store's transaction, budget, events and ownership.
use super::{Agent, AgentWorkMutation, AgentWorkPublicationParents, ApplyError, SandboxStoreError};
use crate::{
    sandbox::agent_process_proof::DurableAgentControlReceipt,
    store::{
        agent_control_attempt::{stored, BodyError, Stage},
        agent_control_lineage::{ControlSnapshot, READERS},
        agent_control_receipt::stop_parts,
        agent_control_transaction::restart_publication::settle_stop_budget,
        sandbox_events::append_in_transaction,
        MongoSandboxStore,
    },
};
use cma_core_store::{
    agent_worker_transaction::{
        owner_stop::{self, AcknowledgedStop, FenceEffect, StopSteps},
        startup_ready::AppendEvent,
    },
    guarded::TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use mongodb::{bson::Document, ClientSession};

const APPEND_EVENT: AppendEvent<MongoSandboxStore> = |store, (sandbox, at), kind, session| {
    Box::pin(append_in_transaction(
        store,
        session,
        sandbox,
        at.to_owned(),
        kind,
    ))
};

const FENCE_EFFECT: FenceEffect<MongoSandboxStore> = |store, agent, session| {
    Box::pin(async move {
        store
            .fence_agent_effect_transaction(agent, session)
            .await
            .map_err(BodyError::from)
    })
};

const STOP_STEPS: StopSteps<MongoSandboxStore> = StopSteps {
    readers: READERS,
    settle_budget: settle_stop_budget,
    append_event: APPEND_EVENT,
    fence_effect: FENCE_EFFECT,
};

pub(super) async fn settle(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    owner_stop::settle_interrupted(
        (store, settle_stop_budget),
        (row, current),
        mutation,
        parents,
        stop_parts,
        session,
    )
    .await
    .map_err(ApplyError::from)
}

impl MongoSandboxStore {
    /// The authenticated Stop effect runs before this transaction. Bind its
    /// receipt and terminal history to the current Agent, hierarchy and lease.
    pub(crate) async fn settle_scoped_owner_stop(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        parents: &AgentWorkPublicationParents,
        completed_at: String,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let stop = AcknowledgedStop {
            agent,
            lease,
            receipt: acknowledgement,
            parts: stop_parts,
            parents,
            completed_at: &completed_at,
        }
        .admitted()?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::OwnerStop,
                (self, &stop),
                |&(store, stop), scope| {
                    Box::pin(stop.settle((store, store.core()), &STOP_STEPS, scope))
                },
            )
            .await?;
        stop.finish((self, self.core()), READERS, completion).await
    }

    /// Stage the Worktree and Sandbox writes after the guarded Agent Stop write.
    /// The caller owns the fenced settlement transaction and its commit.
    pub(in crate::store) async fn finish_stop_companions(
        &self,
        tx: &mut ClientSession,
        snapshot: &ControlSnapshot,
        at: &str,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        owner_stop::finish_stop_companions((self, self.core()), APPEND_EVENT, tx, snapshot, at)
            .await
            .map_err(stored)
    }
}
