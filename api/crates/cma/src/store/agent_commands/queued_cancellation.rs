use crate::store::agent_ownership::admission::store_deadline;
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, QueuedCancellationOutcome, QueuedCancellationReservation,
};

use super::ApplyError;
use crate::store::agent_log_segments::{
    command_worker, terminal, transaction_scope::TransactionScope,
};
use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};

pub(in crate::store) mod apply;

pub(super) async fn run(
    store: &MongoSandboxStore,
    request: QueuedCancellationReservation,
) -> Result<QueuedCancellationOutcome, CommandLedgerError> {
    enum Step {
        Committed(QueuedCancellationOutcome),
        Retry {
            yield_now: bool,
        },
        Unknown(
            QueuedCancellationOutcome,
            Option<terminal::Receipt>,
            Option<mongodb::bson::Timestamp>,
        ),
    }

    request.validate()?;
    let member = store.admitted_owner_member(&request.command.envelope.agent_id);
    for _ in 0..TRANSACTION_ATTEMPTS {
        request.command.require_current_authority()?;
        let (mut session, admission) = store
            .open_admitted_session(member.as_deref(), store_deadline(), "command_cancel")
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let step = with_member_permit(admission, async {
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let applied = Box::pin(command_worker::cancel(store, &request, &mut scope)).await;
            let session = scope.release();
            let (result, receipt) = match applied {
                Ok(result) => result,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    if is_transient(&error) || is_duplicate_key(&error) {
                        return Ok(Step::Retry { yield_now: true });
                    }
                    return Err(CommandLedgerError::Unavailable);
                }
            };
            if let Err(error) = request.command.require_current_authority() {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(Step::Committed(result)),
                CommitOutcome::Retry(_) => Ok(Step::Retry { yield_now: false }),
                CommitOutcome::Unknown(_) => {
                    Ok(Step::Unknown(result, receipt, session.operation_time()))
                }
                CommitOutcome::Failed(_) => Err(CommandLedgerError::Unavailable),
            }
        })
        .await?;
        match step {
            Step::Committed(result) => return Ok(result),
            Step::Retry { yield_now } => {
                if yield_now {
                    tokio::task::yield_now().await;
                }
            }
            Step::Unknown(result, receipt, op_time) => {
                if terminal::reconcile(store, receipt.as_ref(), op_time).await? {
                    return Ok(result);
                }
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(CommandLedgerError::Conflict)
}

use layer2_core::sandbox::agent_io::validate_command_reservation_policy;
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::{bson::Document, ClientSession};

pub(in crate::store::agent_commands) async fn current_with_observation(
    store: &MongoSandboxStore,
    request: &QueuedCancellationReservation,
    session: &mut ClientSession,
    matches: impl FnOnce(&Agent, &Sandbox) -> bool,
) -> Result<Option<(Agent, Sandbox, Document)>, ApplyError> {
    store
        .bindings
        .conversation_authority(request.command.binding.as_ref(), session)
        .await
        .map_err(crate::store::bindings::command_fence_error)?;
    let (row, agent, parent, policy_row, _) = super::read_control_resources(
        store,
        &request.command.envelope.agent_id,
        None,
        session,
    )
    .await?;
    request.validate_current_identity(&agent, &parent)?;
    if !matches(&agent, &parent) {
        return Ok(None);
    }
    let policy = policy_row
        .as_ref()
        .map(crate::store::resource_access::read_inventory_policy)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    validate_command_reservation_policy(&request.command, &parent, policy.as_ref())?;
    Ok(Some((agent, parent, row)))
}


pub(super) async fn fence_resources(
    store: &MongoSandboxStore,
    agent: &Agent,
    parent: &Sandbox,
    agent_update: Option<Document>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    cma_core_store::agent_commands::queued_resource_fences::resources(
        &store.agents,
        &store.sandboxes,
        agent,
        parent,
        agent_update,
        session,
        crate::store::work_schema::for_collection,
    )
    .await
}
