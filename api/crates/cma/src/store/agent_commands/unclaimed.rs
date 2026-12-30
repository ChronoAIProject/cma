use cma_core_store::{
    command_reservation_fence::rules::write_matched,
    unclaimed_command_refusal::{
        commit, filter,
        rules::{refusal_identity, revive_custody, ExpectedKey, RefusalWrite, StoredKey},
    },
};
use mongodb::{bson::doc, ClientSession};

use super::{records, worker_apply, ApplyError};
use crate::store::agent_log_segments::{
    command_worker, terminal, transaction_scope::TransactionScope,
};
use crate::store::agent_ownership::admission::store_deadline;
use crate::store::sandbox_mongo::{
    commit_transaction, is_transient, CommitOutcome, MongoSandboxStore, TRANSACTION_ATTEMPTS,
};
use crate::store::transaction_terminal::{with_member_permit, GuardedTerminal as _};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandFailureCode, CommandLedgerError,
};

pub(super) async fn run(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    revision: u64,
    code: CommandFailureCode,
    now: String,
) -> Result<(), CommandLedgerError> {
    enum Step {
        Committed,
        Retry,
        Unknown(Option<terminal::Receipt>, Option<mongodb::bson::Timestamp>),
    }

    let member = store.admitted_owner_member(&expected.receipt.envelope.agent_id);
    for _ in 0..TRANSACTION_ATTEMPTS {
        let (mut session, admission) = store
            .open_admitted_session(member.as_deref(), store_deadline(), "command_refuse")
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let step = with_member_permit(admission, async {
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let result = Box::pin(command_worker::refuse(
                store,
                expected,
                revision,
                code,
                now.clone(),
                &mut scope,
            ))
            .await;
            let session = scope.release();
            let receipt = match result {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error);
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    if is_transient(&error) {
                        return Ok(Step::Retry);
                    }
                    return Err(CommandLedgerError::Unavailable);
                }
            };
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(Step::Committed),
                CommitOutcome::Retry(_) => Ok(Step::Retry),
                CommitOutcome::Unknown(_) => Ok(Step::Unknown(receipt, session.operation_time())),
                CommitOutcome::Failed(_) => Err(CommandLedgerError::Unavailable),
            }
        })
        .await?;
        match step {
            Step::Committed => return Ok(()),
            Step::Retry => continue,
            Step::Unknown(receipt, op_time) => {
                if terminal::reconcile(store, receipt.as_ref(), op_time).await? {
                    return Ok(());
                }
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    Err(CommandLedgerError::Conflict)
}

// formal: core — Read the exact command and execute its guarded refusal in the caller transaction. | unclaimed_command_refusal::rules::refusal_identity | unclaimed_command_refusal::rules::refusal_writes
pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    expected: &AdmittedAgentCommand,
    revision: u64,
    code: CommandFailureCode,
    now: String,
    session: &mut ClientSession,
) -> Result<AdmittedAgentCommand, ApplyError> {
    let row = store
        .agent_commands
        .find_one(doc! {"_id":expected.receipt.envelope.command_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(CommandLedgerError::NotFound)?;
    // The Revive transaction owns the outcome while the command is parked.
    if revive_custody(
        row.get_str("status").ok() == Some(records::ADMITTED),
        row.contains_key("revive_operation"),
    ) {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    let mut current = records::read(&row)?;
    if !refusal_identity(
        current.receipt == expected.receipt,
        ExpectedKey(expected.key_sha256.as_str()),
        StoredKey(current.key_sha256.as_str()),
    ) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    current.reject_unclaimed(revision, code, now)?;
    let agent =
        worker_apply::load_agent(store, &current.receipt.envelope.agent_id, session).await?;
    commit(session, |session, step| {
        let (agent, current) = (&agent, &current);
        async move {
            match step {
                RefusalWrite::Parent => {
                    if !worker_apply::fence_parent(store, agent.as_ref(), session).await? {
                        return Err(CommandLedgerError::StaleClaim.into());
                    }
                }
                RefusalWrite::Source => {
                    let mut fields = records::document(current)?;
                    fields.remove("_id");
                    let filter = filter(current.receipt.envelope.command_id.as_str(), revision)?;
                    let changed = store
                        .agent_commands
                        .update_one(filter, doc! {"$set": fields})
                        .session(&mut *session)
                        .await?;
                    if !write_matched(changed.matched_count) {
                        return Err(CommandLedgerError::StaleClaim.into());
                    }
                }
                RefusalWrite::ReleaseBudget => {
                    super::super::budget::release_unexecuted(store, current, session).await?;
                }
            }
            Ok::<_, ApplyError>(session)
        }
    })
    .await?;
    Ok(current)
}
