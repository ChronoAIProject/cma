//! Run the transactions that record the Open of a restarting Agent.
use super::{wait_for_reconciliation, CONTROL_ATTEMPTS, READERS};
use crate::store::{
    agent_control_attempt::FENCE_EFFECT,
    agent_ownership::admission::{store_deadline, AdmittedOpenError},
    sandbox_mongo::MongoSandboxStore,
    transaction_terminal::with_member_permit,
};
use cma_core_store::agent_control_transaction::restart_dispatch::{
    self, attempt, read_back, DispatchAttempt, DispatchSteps,
};
pub(in crate::store) use cma_core_store::{
    agent_restart_dispatch::{live_lease_expression, live_restart_expression},
    agent_restart_work::{read_work, DISPATCH_FIELD},
};
use layer2_core::sandbox::{
    store::{AgentRestartDispatch, AgentRestartWork, SandboxStoreError},
    Agent,
};

/// The decoders, the launch options and the fence of this application.
const STEPS: DispatchSteps<MongoSandboxStore> = DispatchSteps {
    readers: READERS,
    runtime_options: crate::sandbox::runtime_options,
    fence_effect: FENCE_EFFECT,
};

// formal: no decision — Supply this store's records and decoders.
pub(in crate::store) async fn load_restart_work(
    store: &MongoSandboxStore,
    claimed: &Agent,
) -> Result<AgentRestartWork, SandboxStoreError> {
    restart_dispatch::load_restart_work(store.core(), READERS, claimed).await
}

/// Admit one session for each attempt, until one of them has an answer or none is left.
pub(in crate::store) async fn prepare_restart_dispatch(
    store: &MongoSandboxStore,
    request: &AgentRestartDispatch,
) -> Result<Agent, SandboxStoreError> {
    let member = store.admitted_owner_member(&request.claimed.id);
    for number in 0..CONTROL_ATTEMPTS {
        crate::store::workspace_admission::retry::retry_delay(number).await;
        let opened = store.open_admitted_session(
            member.as_deref(),
            store_deadline(),
            "restart_dispatch_prepare",
        );
        let (mut session, admission) = opened.await.map_err(AdmittedOpenError::into_store)?;
        let source = (store.logs(), store.core());
        let ended = with_member_permit(admission, async {
            attempt(source, &STEPS, request, &mut session).await
        });
        match ended.await? {
            DispatchAttempt::Recorded(agent) => return Ok(*agent),
            DispatchAttempt::Again => continue,
            DispatchAttempt::Unconfirmed(unconfirmed) => {
                let (store, request) = (store.clone(), request.clone());
                return wait_for_reconciliation("agent restart dispatch", async move {
                    let source = (store.logs(), store.core());
                    read_back(source, READERS, &request, *unconfirmed).await
                })
                .await
                .map_err(SandboxStoreError::Unavailable)?;
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}
