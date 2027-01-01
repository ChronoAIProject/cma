use super::restart_publication;
use super::*;
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::{
    agent_control_lineage::fence_restart_lineage,
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{
        publication,
        transaction_scope::{StoreScope, TransactionScope},
        writer_commit::PublicationInput,
    },
    sandbox_mongo::is_duplicate_key,
    work_publication::FenceError,
};
use cma_core_store::agent_control_transaction::{
    restart_admission::{
        accept_caller, admission_capacity, admission_identity, admission_write, custody,
        keep_command_order, read_back, replayed, require_room, settle_admission, source_to_repair,
        AdmissionWrite, ReceiptReaders,
    },
    restart_pin,
};
use cma_core_store::agent_restart_dispatch::decode_field;
pub(in crate::store) use cma_core_store::agent_restart_predecessor::ACTIVE_RESTART_FIELD;
use cma_core_store::agent_restart_receipt as receipts;
use cma_core_store::agent_restart_work::receipt_key;
use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{AgentRestartAcceptance, AgentRestartRequest, AgentRestartSource},
};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentResponse};

pub(in crate::store) mod plan;
use plan::plan;

/// How this application reads its own receipts.
const RECEIPTS: ReceiptReaders = ReceiptReaders {
    settled: settled_restart,
    proves: |request, response| DurableAgentControlReceipt::restart(request, response).is_ok(),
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

pub(in crate::store) async fn schedule_restart(
    store: &MongoSandboxStore,
    request: AgentRestartRequest,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    accept_caller(&request)?;
    for attempt in 0..CONTROL_ATTEMPTS {
        super::super::workspace_admission::retry::retry_delay(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let (acceptance, publication, fresh, wake) = match apply(store, &request, scope).await {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    ApplyError::Driver(error)
                        if is_transient(&error) || is_duplicate_key(&error) =>
                    {
                        continue;
                    }
                    ApplyError::Driver(error) => return Err(unavailable(error)),
                    ApplyError::Domain(error) => return Err(error),
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                if let Some(sandbox_id) = wake {
                    store.notify_agent_admitted(&sandbox_id);
                }
                return Ok(acceptance);
            }
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) if !fresh => continue,
            CommitOutcome::Unknown(error) => {
                let at = session
                    .operation_time()
                    .ok_or_else(|| unknown_control(&error))?;
                let reader = store.clone();
                let (reconciled, reconciled_wake) =
                    wait_for_reconciliation("agent restart admission", async move {
                        let stores = (reader.logs(), reader.core());
                        read_back(stores, READERS, &request, &acceptance, publication, at).await
                    })
                    .await
                    .map_err(AgentControlStoreError::Unavailable)??;
                if let Some(sandbox_id) = reconciled_wake {
                    store.notify_agent_admitted(&sandbox_id);
                }
                return Ok(reconciled);
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(AgentControlStoreError::Conflict)
}

type ApplyRestart = (
    AgentRestartAcceptance,
    Option<restart_publication::RecordedRestart>,
    bool,
    Option<layer2_core::SandboxId>,
);

async fn apply(
    store: &MongoSandboxStore,
    request: &AgentRestartRequest,
    mut scope: TransactionScope<'_>,
) -> Result<ApplyRestart, ApplyError> {
    let mut current = scope.control_snapshot(store, &request.target).await?;
    let records = receipts::records(store);
    let recorded = scope
        .find_one(&records, doc! {"_id": receipt_key(&request.claim)})
        .await
        .map_err(ApplyError::Driver)?;
    if let Some(row) = recorded {
        let (acceptance, wake) =
            replayed(&request.claim, &row, &current).map_err(ApplyError::Domain)?;
        return Ok((acceptance, None, false, wake));
    }

    let repaired = match source_to_repair(request) {
        Some(source) => store
            .restore_rollback_closure(
                &mut current.row,
                &current.agent,
                &current.sandbox,
                &source.stop,
                Some(&mut scope),
            )
            .await
            .map_err(store_error)
            .map_err(ApplyError::Domain)?,
        None => false,
    };
    let (mut next, acceptance, logs) = plan(store, &current, request, &mut scope).await?;
    let custody = custody(&current.row, &acceptance, &mut next)?;
    // New command reservations update the Agent in the same transaction as the
    // lane order. The Agent CAS forces either admission to retry on overlap.
    let command_order = scope
        .find_one(
            &store.agent_command_orders,
            doc! {"_id": current.agent.id.as_str()},
        )
        .await
        .map_err(ApplyError::Driver)?
        .as_ref()
        .map(|row| crate::store::agent_commands::lane_records::read(row, current.agent.id.as_str()))
        .transpose()
        .map_err(|error| ApplyError::Domain(AgentControlStoreError::Corrupt(error.to_string())))?
        .map(|lane| lane.last_order);
    keep_command_order(&current.agent, command_order, &mut next)?;
    scope
        .fence_ordinary_work(store)
        .await
        .map_err(|error| match error {
            FenceError::Domain(error) => ApplyError::Domain(store_error(error)),
            FenceError::Driver(error) => ApplyError::Driver(error),
        })?;
    let live = scope
        .live_agents(
            store,
            &current.agent.sandbox_id,
            &current.agent.workspace_id,
        )
        .await
        .map_err(log_error)?;
    require_room(live, current.sandbox.limits.max_agents_per_workspace)?;
    let AdmissionWrite { update, proof } =
        admission_write(&current, &custody, &next, &acceptance, repaired, &RECEIPTS)?;
    let identity = admission_identity(&request.claim, &acceptance);
    let (publication, session) = restart_publication::record(
        store,
        scope,
        &current.row,
        PublicationInput {
            operation: &identity,
            current: &current.agent,
            next: &next,
            logs: &logs,
            capacity: admission_capacity(&logs),
            result_digest: publication::result_digest(&acceptance)
                .map_err(store_error)
                .map_err(ApplyError::Domain)?,
        },
        update,
    )
    .await?;
    plan::settle_historical_first_message(store, &current.agent, &logs, session).await?;
    // Keep the existing parent write-conflict fence shared with Agent creation.
    fence_restart_lineage(store, &current, &acceptance.operation_id, session).await?;
    let (stores, lease) = ((store.logs(), store.core()), (&custody, proof));
    settle_admission(stores, request, lease, (&next, &acceptance), session).await?;
    let wake = Some(current.agent.sandbox_id);
    Ok((acceptance, publication, true, wake))
}

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => ApplyError::Domain(store_error(error)),
    }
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
