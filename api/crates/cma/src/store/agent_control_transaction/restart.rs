//! Run the transactions that admit a Restart of an Agent.
use super::restart_publication::settle_stop_budget;
use super::*;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::{
    agent_capacity_recovery::settlement::live_agents, agent_control_receipt::stop_parts,
    agent_worker_transaction::settle_first_message,
    sandbox_mongo::credit_standing::CHECK_PARENT_CREDIT,
};
use cma_core_store::agent_control_transaction::{
    restart_admission::{
        accept_caller,
        attempt::{attempt, AdmissionAttempt, AdmissionSteps, UnconfirmedAdmission},
        read_back, ReceiptReaders,
    },
    restart_pin,
};
use cma_core_store::agent_restart_dispatch::decode_field;
pub(in crate::store) use cma_core_store::agent_restart_predecessor::ACTIVE_RESTART_FIELD;
use cma_core_store::credit_standing::ParentCredit;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRestartAcceptance, AgentRestartRequest, AgentRestartSource},
};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentResponse};

pub(in crate::store) mod plan;

/// The decoders, the counts and the fences of this application.
const STEPS: AdmissionSteps<MongoSandboxStore, DurableAgentControlReceipt> = AdmissionSteps {
    readers: READERS,
    receipts: ReceiptReaders {
        settled: settled_restart,
        proves: |request, response| DurableAgentControlReceipt::restart(request, response).is_ok(),
    },
    stop_parts,
    fence_work: |store, session| {
        Box::pin(crate::store::work_publication::fence_transaction(
            store, session,
        ))
    },
    live_agents,
    settle_budget: settle_stop_budget,
    settle_first_message,
};

/// Read what the last settled Restart left; a settled Stop leaves nothing for a relay.
fn settled_restart(
    row: &mongodb::bson::Document,
) -> Result<Option<(MutationProvenance, RestartAgentResponse)>, SandboxStoreError> {
    let finality = decode_field::<DurableAgentControlReceipt>(row, "agent_restart_finality")?;
    Ok(match finality {
        Some(DurableAgentControlReceipt::Restart {
            provenance,
            response,
        }) => Some((provenance, response)),
        _ => None,
    })
}

/// Admit one session for each attempt, until one of them has an answer or none is left.
pub(in crate::store) async fn schedule_restart(
    store: &MongoSandboxStore,
    request: AgentRestartRequest,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    accept_caller(&request)?;
    let credit = store
        .credit_preflight_for_sandbox(&request.target.sandbox_id)
        .await
        .ok()
        .flatten();
    for number in 0..CONTROL_ATTEMPTS {
        super::super::workspace_admission::retry::retry_delay(number).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let source = (store.logs(), store.core());
        let credit = ParentCredit {
            preflight: credit.as_ref(),
            check: CHECK_PARENT_CREDIT,
        };
        let attempted = attempt(source, &STEPS, &request, credit, &mut session).await?;
        let (acceptance, wake) = match attempted {
            AdmissionAttempt::Accepted(accepted) => *accepted,
            AdmissionAttempt::Again => continue,
            AdmissionAttempt::Unconfirmed(unconfirmed) => {
                let reader = store.clone();
                wait_for_reconciliation("agent restart admission", async move {
                    let source = (reader.logs(), reader.core());
                    let UnconfirmedAdmission {
                        proposed,
                        publication,
                        at,
                    } = *unconfirmed;
                    read_back(source, READERS, &request, &proposed, publication, at).await
                })
                .await
                .map_err(AgentControlStoreError::Unavailable)??
            }
        };
        if let Some(sandbox_id) = wake {
            store.notify_agent_admitted(&sandbox_id);
        }
        return Ok(acceptance);
    }
    Err(AgentControlStoreError::Conflict)
}

impl MongoSandboxStore {
    pub(crate) async fn scoped_restart_source(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentRestartSource, SandboxStoreError> {
        restart_pin::running_source(self.core(), agent, lease).await
    }
}
