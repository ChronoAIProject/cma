//! Give the publication of a finished Restart this store's transaction, budget, events and ownership.
use super::{owner_stop::SETTLEMENT_STEPS, Agent, SandboxStoreError};
use crate::{
    sandbox::agent_process_proof::DurableAgentControlReceipt,
    store::{
        agent_control_attempt::Stage, agent_control_receipt::restart_parts, MongoSandboxStore,
    },
};
use cma_core_store::{
    agent_restart_dispatch::PinnedRestartDispatch,
    agent_worker_transaction::restart_ready::publication::ReopenedRestart,
    guarded::TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;

impl MongoSandboxStore {
    pub(crate) async fn publish_scoped_restart_ready(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        dispatch: &PinnedRestartDispatch,
        acknowledgement: &DurableAgentControlReceipt,
        at: &str,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let restart = ReopenedRestart {
            agent,
            lease,
            dispatch,
            receipt: acknowledgement,
            parts: restart_parts,
            published_at: at,
        }
        .admitted()?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartReady,
                (self, &restart),
                |&(store, restart), scope| {
                    Box::pin(restart.settle((store.logs(), store.core()), &SETTLEMENT_STEPS, scope))
                },
            )
            .await?;
        restart.finish((self.logs(), self.core()), completion).await
    }
}
