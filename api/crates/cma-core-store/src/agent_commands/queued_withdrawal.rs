use crate::store::agent_ownership::admission::store_deadline;
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use cma_core_store::agent_commands::queued_cancellation::QueuedInputEffects;
use layer2_core::{
    resource_access::ResourcePolicyRecord,
    sandbox::{
        agent_io::{CommandLedgerError, QueuedCancellationOutcome, QueuedCancellationReservation},
        binding::BindingConversationAuthority,
        Agent, Sandbox,
    },
};
use mongodb::{bson::Document, ClientSession};

use super::ApplyError;
use crate::store::agent_log_segments::{
    command_worker, terminal, transaction_scope::TransactionScope,
};
use crate::store::sandbox_mongo::{
    commit_transaction, is_duplicate_key, is_transient, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use crate::store::{bindings, cancel_output_revisions, resource_access, sandboxes};

/// The withdrawal itself lives in Core Store. These forwards serve the callers
/// that hold an open worker or revive transaction.
pub(in crate::store) mod apply {
    use layer2_core::sandbox::agent_io::{
        AdmittedAgentCommand, QueuedCancellationOutcome, QueuedCancellationReservation,
    };
    use mongodb::ClientSession;

    use super::super::ApplyError;
    use crate::store::sandbox_mongo::MongoSandboxStore;

    pub(in crate::store) async fn apply(
        store: &MongoSandboxStore,
        request: &QueuedCancellationReservation,
        session: &mut ClientSession,
    ) -> Result<QueuedCancellationOutcome, ApplyError> {
        store
            .core()
            .cancel_queued_response_in_session(store, request, session)
            .await
    }

    pub(in crate::store::agent_commands) async fn validate_revive_cancellation(
        store: &MongoSandboxStore,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        store
            .core()
            .require_withdrawal_receipt_in_session(response, session)
            .await
    }
}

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

impl QueuedInputEffects for MongoSandboxStore {
    async fn conversation_authority(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        self.bindings
            .conversation_authority(proof, session)
            .await
            .map_err(bindings::command_fence_error)
    }

    fn policy_collection(&self) -> &str {
        self.resource_policies.name()
    }

    fn read_sandbox(&self, row: &Document) -> Result<Sandbox, CommandLedgerError> {
        sandboxes::read_sandbox(row).map_err(|_| CommandLedgerError::Corrupt)
    }

    fn read_policy(&self, row: &Document) -> Result<ResourcePolicyRecord, CommandLedgerError> {
        resource_access::read_inventory_policy(row).map_err(|_| CommandLedgerError::Corrupt)
    }

    fn withdrawal_update(&self, row: &Document, agent: &Agent, replay: bool) -> Option<Document> {
        cancel_output_revisions::withdrawal_update(row, agent, replay)
    }
}
