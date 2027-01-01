//! Write one change of a conversation in the transaction of its caller.
//! Nothing here starts, commits or aborts that transaction.

use std::future::Future;

use cma_kit_mongo::signed;
use layer2_core::{
    sandbox::{
        agent_io::CommandDispatch,
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            SandboxStoreError,
        },
        Agent,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

use crate::{
    agent_log_codec::log_document,
    agent_log_segments::{
        conversation::{
            adoption::settled_summary,
            prepare_mutation, require_full_log,
            rules::{batch_capacity, InstalledCheckpoint},
            ConversationReceipt, ConversationWork,
        },
        log_store::{agent_database, AgentLogs},
        read_observation::ReadPort,
        writer_plan::AppendCapacity,
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::publication_summary,
        legacy_append::{ensure_append_capacity, prepare_append},
        scan_telemetry::ScanCaller,
    },
    checkpoint_replay_authority::checkpoint_lease_record,
    cleanup_admission,
    conversation_admission::ConversationAuthority,
    conversation_append::append_filter,
    conversation_checkpoint_storage::{
        read as read_checkpoint, CheckpointWriteError, CheckpointWritePort, Publication,
    },
    conversation_mutation_validation::validate_mutation,
    lifecycle_transaction::integrity_write::{classify_aggregate_write, classify_log_write},
    sandbox_storage::agent_records::agent_replacement_fields,
    sandbox_transactions::ApplyError,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

#[doc(hidden)]
pub mod rules;
use rules::{
    context_boundary, legacy_plan, turn_step, unsettled_commands, ContextBoundary, TurnProgress,
    TurnStep,
};

type Applied<T> = Result<T, TransactionLogError>;

/// The steps of a conversation write that are not in this crate, each time on the caller's session.
/// An error ends the transaction. It is a driver error or the refusal of the step, and both are kept.
///
/// Only `apply_budget` stays, because this crate does not depend on the usage of a turn. The other three
/// are temporary. Who moves one of these steps into this crate removes its method in the same commit and
/// calls the step directly. Who moves the last one checks that only `apply_budget` is left.
pub trait TurnPublicationPort: ConversationAuthority + CheckpointWritePort {
    /// Stage the money of the turn that this write starts, continues or ends.
    fn apply_budget(
        &self,
        current: &Agent,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<()>> + Send;
    /// Temporary. Whether the call behind the approval still takes an answer. The caller decides what follows.
    fn answer_accepted(
        &self,
        current: &Agent,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<bool>> + Send;
    /// Temporary. Compare the first message of the Agent with its receipt.
    fn require_first_message(
        &self,
        current: &Agent,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<()>> + Send;
    /// Temporary. Bind the command, its lane and its dispatch.
    fn bind_command(
        &self,
        current: &Agent,
        latest_turn: Option<u64>,
        mutation: &AgentConversationMutation,
        session: &mut ClientSession,
    ) -> impl Future<Output = Applied<Option<CommandDispatch>>> + Send;
}

/// One publication on a log without segments.
pub struct UnsegmentedPublication<'a> {
    pub caller: ScanCaller,
    pub observed: (Agent, Document),
    pub mutation: &'a AgentConversationMutation,
    pub capacity: Option<&'a AgentConversationCapacitySettlement>,
    /// The checkpoint that the caller stores. Without one, the published text of a closed turn is finished.
    pub checkpoint: Option<&'a AgentMessageCheckpoint>,
    pub installs: InstalledCheckpoint,
    pub installed: Option<Publication<'a>>,
}

// formal: blocked — Name the writer to the totals of the log scans. | Process counters | The name is counted and changes no answer. | conversation_publication::a_scan_is_counted_for_its_writer
pub fn scan_caller(conversation: bool) -> ScanCaller {
    if conversation {
        ScanCaller::ConversationPublication
    } else {
        ScanCaller::Checkpoint
    }
}

// formal: core — Find the commands of this Agent that have not ended. | conversation_publication::rules::unsettled_commands
pub fn unsettled_filter(agent: &AgentId) -> Document {
    let query = unsettled_commands();
    doc! {
        query.agent: agent.as_str(),
        query.status: { "$nin": query.settled.to_vec() },
    }
}

/// Check what must hold before a write is prepared. The reservation of a command also writes this Agent,
/// so this transaction cannot miss a message that was admitted meanwhile and then take its idle boundary.
// formal: core — Read the commands only for a new context, then compare the first message. | MongoDB transaction | The reservation of a command writes the same Agent. | conversation_publication::rules::context_boundary
pub async fn validate_preconditions<A: TurnPublicationPort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Applied<()> {
    let renews = mutation.is_managed_context_admission();
    let mut unsettled = None;
    loop {
        match context_boundary(renews, unsettled) {
            ContextBoundary::ReadCommands => {
                let commands = CoreStore::new(agent_database(store)).command_rows();
                let found = commands
                    .find_one(unsettled_filter(&mutation.agent.id))
                    .session(&mut *session)
                    .await
                    .map_err(TransactionLogError::Driver)?;
                unsettled = Some(found.is_some());
            }
            ContextBoundary::Conflict => return Err(SandboxStoreError::Conflict.into()),
            ContextBoundary::Open => break,
        }
    }
    let application = store.application;
    application
        .require_first_message(current, mutation, session)
        .await
}

/// Admit the write, stage its money, ask whether its answer still counts, and bind its command.
/// A late answer is final: the command that carried it fails instead of waiting at the head of the queue
/// for a retry that cannot succeed. The caller aborts the transaction, and with it the staged money.
// formal: core — Take one step after the other until the write is bound or its answer came too late. | MongoDB transaction | A settlement of capacity is not admitted again. | conversation_publication::rules::turn_step
pub async fn bind_domain<A: TurnPublicationPort, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    capacity: bool,
    session: &mut ClientSession,
) -> Applied<Option<CommandDispatch>> {
    let application = store.application;
    let answers = mutation.answers_approval();
    let mut done = TurnProgress {
        admitted: false,
        paid: false,
        accepted: None,
    };
    loop {
        match turn_step(capacity, answers, done) {
            TurnStep::Admit => {
                CoreStore::new(agent_database(store))
                    .admit_conversation_write(application, current, mutation, session)
                    .await?;
                done.admitted = true;
            }
            TurnStep::Pay => {
                application.apply_budget(current, mutation, session).await?;
                done.paid = true;
            }
            TurnStep::Ask => {
                let accepted = application.answer_accepted(current, session).await?;
                done.accepted = Some(accepted);
            }
            TurnStep::End => return Err(SandboxStoreError::AuthorityEnded.into()),
            TurnStep::Bind => {
                return application
                    .bind_command(current, latest_turn, mutation, session)
                    .await;
            }
        }
    }
}

/// Publish on a log without segments.
// formal: core — Prove the log as far as the checkpoint allows, prepare the entries, bind the command, then replace the Agent and add the entries. | MongoDB transaction, BSON and domain validation | Nothing is written before the command is bound. Also decided by agent_log_segments::conversation::rules::batch_capacity. | conversation_publication::rules::legacy_plan
pub async fn publish_unsegmented<A: TurnPublicationPort, P: ReadPort>(
    work: &ConversationWork<'_, A, P>,
    publication: UnsegmentedPublication<'_>,
    session: &mut ClientSession,
) -> Applied<ConversationReceipt> {
    let (store, application) = (work.store, work.store.application);
    let (current, row) = publication.observed;
    let (mutation, capacity) = (publication.mutation, publication.capacity);
    (work.fence_running_work)(application, &mutation.agent.id, session).await?;
    validate_preconditions(store, &current, mutation, session).await?;
    let plan = legacy_plan(publication.installs);
    // These two proof futures are large in debug builds. Keep their state off this stack.
    let summary = if plan.head_only {
        Box::pin(settled_summary(store, &current, &row, session)).await?
    } else {
        let caller = publication.caller;
        Box::pin(publication_summary(store, caller, &current, &row, session)).await?
    };
    let semantic = summary.semantic().cloned().ok_or_else(|| {
        let missing = "trusted Agent log metadata has no semantic checkpoint";
        SandboxStoreError::Corrupt(missing.into())
    })?;
    if let Some(proof) = capacity {
        proof.validate_snapshot(&current, read_checkpoint(&row)?.as_ref())?;
        let refused = refused_entries(proof)?;
        let fits = ensure_append_capacity(&summary, &refused, AppendCapacity::Normal);
        require_full_log(fits.map(|()| true))?;
    } else {
        validate_mutation(&current, summary.entry_count(), mutation)?;
    }
    cleanup_admission::require(&row, &current, mutation)?;
    let prepared = prepare_mutation(&row, &current, mutation, publication.checkpoint)?;
    let effective = prepared.effective();
    let append = prepare_append(
        &current,
        &summary,
        &prepared.logs,
        effective.agent.revision,
        semantic.after_append(&prepared.logs, &effective.agent)?,
        batch_capacity(capacity.is_some(), prepared.spliced()),
    )?;
    let command_dispatch = Box::pin(bind_domain(
        store,
        &current,
        semantic.latest_turn(),
        effective,
        capacity.is_some(),
        session,
    ))
    .await?;
    replace_agent(
        work,
        (&current, &row),
        effective,
        append.integrity,
        publication.installed,
        session,
    )
    .await?;
    if plan.carries {
        CoreStore::new(agent_database(store))
            .carry_message_checkpoint(&row, &current, &effective.agent, session, application)
            .await
            .map_err(checkpoint_refusal)?;
    }
    insert_entries(store, &append.documents, session).await?;
    (work.enqueue_suggestions)(application, &effective.agent, &prepared.logs, session).await?;
    Ok(ConversationReceipt {
        segmented: None,
        command_dispatch,
        agent: effective.agent.clone(),
        logs: prepared.logs,
    })
}

// formal: no decision — Encode the entries that the full log refused, in their order.
fn refused_entries(
    proof: &AgentConversationCapacitySettlement,
) -> Result<Vec<RawDocumentBuf>, SandboxStoreError> {
    let encoded = proof.refused().iter().map(|entry| {
        RawDocumentBuf::try_from(&log_document(entry)?)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    });
    encoded.collect()
}

/// Replace exactly the Agent row that was read.
// formal: core — Set the new Agent with its log proof, its installed checkpoint and its head, and accept one matched row only. | MongoDB transaction and BSON | The filter names the row that was read. | worktrees::rules::cas_matched_one
async fn replace_agent<A: TurnPublicationPort, P: ReadPort>(
    work: &ConversationWork<'_, A, P>,
    source: (&Agent, &Document),
    mutation: &AgentConversationMutation,
    integrity: Document,
    installed: Option<Publication<'_>>,
    session: &mut ClientSession,
) -> Applied<()> {
    let (current, row) = source;
    let next = &mutation.agent;
    let mut fields = agent_replacement_fields(next)?;
    (work.record_passed_output)(row, current, next, &mutation.agent_logs, &mut fields);
    if let Some(checkpoint) = installed {
        checkpoint.install(row, &mut fields, checkpoint_lease_record)?;
    }
    let last_seq = signed(next.conversation.last_seq, "agent log sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    fields.insert("agent_log_integrity_v1", integrity);
    fields.insert("last_seq", last_seq);
    let filter = append_filter(current, row, mutation)?;
    let agents = work.store.agents;
    let replaced = agents
        .update_one(filter, doc! { "$set": fields })
        .session(session)
        .await
        .map_err(|error| write_refusal(classify_aggregate_write(error)))?;
    if cas_matched_one(replaced.matched_count) {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict.into())
    }
}

// formal: blocked — Add the encoded entries in their order and stop at the first refusal. | MongoDB transaction | Decided by lifecycle_transaction::publication_rules::publication_write_failure. | conversation_publication::a_write_is_published_in_one_order
async fn insert_entries<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    entries: &[RawDocumentBuf],
    session: &mut ClientSession,
) -> Applied<()> {
    let rows = store.agent_log.clone_with_type::<RawDocumentBuf>();
    for entry in entries {
        rows.insert_one(entry)
            .session(&mut *session)
            .await
            .map_err(|error| write_refusal(classify_log_write(error)))?;
    }
    Ok(())
}

// formal: blocked — Keep the refusal of the store and the driver error apart. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | conversation_publication::every_write_error_keeps_its_kind
pub fn write_refusal(error: ApplyError) -> TransactionLogError {
    match error {
        ApplyError::Domain(error) => TransactionLogError::Domain(error),
        ApplyError::Driver(error) => TransactionLogError::Driver(error),
    }
}

// formal: blocked — Keep the refusal and the driver error of a checkpoint write, and name a taken key. | MongoDB driver error | Decided by lifecycle_transaction::publication_rules::publication_write_failure. | conversation_publication::every_write_error_keeps_its_kind
pub fn checkpoint_refusal(error: CheckpointWriteError) -> TransactionLogError {
    match error {
        CheckpointWriteError::Domain(error) => TransactionLogError::Domain(error),
        CheckpointWriteError::Driver(error) => TransactionLogError::Driver(error),
        CheckpointWriteError::Write(error) => write_refusal(classify_aggregate_write(error)),
    }
}
