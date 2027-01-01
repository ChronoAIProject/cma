//! Close the first message of a command that has ended before its dispatch.
use futures_util::future::BoxFuture;
use layer2_core::{
    now_rfc3339,
    sandbox::{
        agent_io::AdmittedAgentCommand, store::SandboxStoreError, Agent, AgentLogEntry,
        AgentLogKind, FirstMessageDelivery,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

use super::{corrupt, replay, BindingRows};
use crate::{
    agent_access_requests::worker_rules::{exactly_one_match, next_claim_revision},
    agent_log_segments::{
        log_store::AgentLogs, read_observation::ReadPort, writer_plan::AppendCapacity,
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_append::{audit_checkpoint, prepare_append},
        scan_telemetry::ScanCaller,
        INTEGRITY_FIELD,
    },
    conversation_checkpoint_storage::carry_fields,
    sandbox_storage::agent_records::agent_replacement_fields,
};

#[doc(hidden)]
pub mod rules;
use rules::closes_message;

/// Hold the writer of an Agent in this transaction.
pub type FenceAgent<A> = for<'a> fn(
    &'a A,
    &'a AgentId,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// What the closing of a first message borrows from the application.
pub struct ClosingWork<'c, A, P> {
    pub store: AgentLogs<'c, A, P>,
    pub binding: BindingRows<'c>,
    pub fence_agent: FenceAgent<A>,
}

/// A refusal before the dispatch still closes the first message that was kept for the command.
/// This writes evidence, never an input or an invented turn.
// formal: core — Close the first message of a command that was never dispatched. | MongoDB driver and Layer 2 binding | Prove the binding before the message is read, and hold the writer of the Agent before the message is changed. A missing Agent and a message past its queue change nothing. | trigger_first_messages::projection::rules::closes_message
pub async fn close_undispatched<A: Sync, P: ReadPort>(
    work: ClosingWork<'_, A, P>,
    command: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let envelope = &command.receipt.envelope;
    let was_dispatched = command.work.dispatch.is_some();
    let is_first = envelope.is_first_message();
    if !closes_message(command.status.is_terminal(), was_dispatched, is_first) {
        return Ok(());
    }
    let row = work
        .store
        .agents
        .find_one(doc! {"_id": envelope.agent_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let Some(row) = row else { return Ok(()) };
    let mut agent = P::read_agent(&row)?;
    let binding = replay::receipt(work.binding, &agent, session, false).await?;
    let binding = binding.ok_or(SandboxStoreError::Conflict)?;
    binding.require_command(command).map_err(corrupt)?;
    let message = agent.conversation.first_message.as_mut();
    let message = message.ok_or(SandboxStoreError::Conflict)?;
    if !is_queued(message.state) {
        return Ok(());
    }
    let fence_agent = work.fence_agent;
    fence_agent(work.store.application, &agent.id, session).await?;
    let failure = command.work.failure.as_ref();
    let at = failure.map_or_else(now_rfc3339, |failure| failure.at.clone());
    message
        .fail_common_before_dispatch(at.clone())
        .map_err(corrupt)?;
    append_failure(work.store, &row, agent, at, session).await
}

#[doc(hidden)]
// formal: blocked — Tell whether a first message still waits for its dispatch. | Layer 2 delivery state | Every state after the queue has its own evidence already. | trigger_first_message_projection::only_a_queued_message_is_closed
pub fn is_queued(state: FirstMessageDelivery) -> bool {
    match state {
        FirstMessageDelivery::Queued => true,
        FirstMessageDelivery::DispatchFenced
        | FirstMessageDelivery::WriteConfirmed
        | FirstMessageDelivery::ExecutionObserved
        | FirstMessageDelivery::Completed
        | FirstMessageDelivery::Failed
        | FirstMessageDelivery::RecoveryRequired => false,
    }
}

// formal: core — Record the failed first message on the Agent and as the next entry of its log. | MongoDB driver and BSON | Scan the complete log first, replace the Agent at its read revision and log head, and insert the entry after it. A used up revision is a conflict, and a used up log has no next entry. Also decided by agent_access_requests::worker_rules::exactly_one_match. | agent_access_requests::worker_rules::next_claim_revision
async fn append_failure<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    row: &Document,
    prior: Agent,
    at: String,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let (revision, last) = (prior.revision, prior.conversation.last_seq);
    let mut entries = Vec::new();
    let summary = complete(
        store,
        ScanCaller::ConversationPublication,
        &prior.id,
        last,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    let mut agent = prior.clone();
    agent.revision = next_claim_revision(revision).ok_or(SandboxStoreError::Conflict)?;
    agent.conversation.last_seq =
        next_claim_revision(last).ok_or(SandboxStoreError::SequenceConflict)?;
    agent.updated_at.clone_from(&at);
    let entry = [AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: at,
        kind: AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::Failed,
            recovery_generation: 0,
        },
    }];
    let semantic = audit_checkpoint(store, &prior, &entries, session).await?;
    let prepared = prepare_append(
        &agent,
        &summary,
        &entry,
        agent.revision,
        semantic.after_append(&entry, &agent)?,
        AppendCapacity::Normal,
    )?;
    let mut fields = agent_replacement_fields(&agent)?;
    carry_fields(row, &prior, &agent, &mut fields)?;
    fields.insert(INTEGRITY_FIELD, prepared.integrity);
    fields.insert("last_seq", agent.conversation.last_seq as i64);
    let read = doc! {
        "_id": agent.id.as_str(), "revision": revision as i64, "last_seq": last as i64,
    };
    let written = store
        .agents
        .update_one(read, doc! {"$set": fields})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if !exactly_one_match(written.matched_count) {
        return Err(SandboxStoreError::Conflict.into());
    }
    store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .insert_one(&prepared.documents[0])
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    Ok(())
}
