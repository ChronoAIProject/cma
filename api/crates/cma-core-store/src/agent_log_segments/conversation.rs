//! Ordinary publication in the root's exclusive snapshot transaction.
//! The domain work that the application lends here never starts, restarts,
//! commits or aborts a transaction.
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::agent_log_storage::scan_telemetry::ScanCaller;
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::CommandDispatch,
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            SandboxStoreError,
        },
        turn_timeout, Agent, AgentLogEntry, AgentLogKind,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession,
};

use super::{
    capture::{self, CaptureScope},
    publication::{self, PublicationIdentity},
    read_format,
    read_observation::ReadPort,
    writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    writer_plan::needs_normal_rollover,
    writer_readback, TransactionLogError,
};
use crate::{
    cleanup_admission,
    conversation_checkpoint_storage::{
        carry_fields, finish_published_text, read as read_checkpoint, Publication,
    },
    conversation_terminal_text::rules::next_sequence,
    notice_publication::{AgentNoticeBefore, NoticePublication, NoticePublicationSink},
    sandbox_storage::agent_records::agent_replacement_fields,
};

pub mod adoption;
pub mod checkpoint;
pub mod retirement;
#[doc(hidden)]
pub mod rules;
use rules::{
    answers_replay, batch_capacity, capacity_answer, publication_open, publication_request,
    replay_proof, source_plan, text_was_finished, uses_segments, writer_fence, CapacityAnswer,
    CapacityProbe, InstalledCheckpoint, PublicationRequest, ReplayFacts, ReplayProof, WriterFence,
};

type Applied<T> = Result<T, TransactionLogError>;

/// Who publishes, and the row that the live recorder has read already.
pub type PublicationSource<'a> = rules::Source<&'a mut Document>;

/// What one publication has stored, and what proves it after an uncertain commit.
#[derive(Clone)]
pub struct ConversationReceipt {
    pub segmented: Option<Recorded>,
    pub command_dispatch: Option<CommandDispatch>,
    pub agent: Agent,
    pub logs: Vec<AgentLogEntry>,
}

/// The Agent that a caller expects when it repeats a stored checkpoint.
#[derive(Clone, Copy)]
pub struct ReplayAuthority<'a> {
    pub expected: &'a Agent,
    pub capacity: bool,
    pub repair_anchor: bool,
}

/// One publication on a log without segments.
pub struct UnsegmentedPublication<'a> {
    /// The ordinary writer publishes, not the one of a checkpoint.
    pub conversation: bool,
    pub observed: (Agent, Document),
    pub mutation: &'a AgentConversationMutation,
    pub capacity: Option<&'a AgentConversationCapacitySettlement>,
    pub checkpoint: Option<Publication<'a>>,
    /// Finish the text that was published before the turn closes.
    pub finishes_text: bool,
}

/// Fence the ownership that this member holds.
pub type FenceOwner<S> =
    for<'a> fn(&'a S, &'a OwnershipToken, &'a mut ClientSession) -> BoxFuture<'a, Applied<()>>;

/// Whether Agents have one owning member here, and how its ownership is fenced.
pub struct WriterOwnership<S> {
    pub owned: bool,
    pub fence: FenceOwner<S>,
}

/// Compare a repeated checkpoint with the Agent and the row that hold it.
pub type RequireCheckpointReplay = fn(
    ReplayAuthority<'_>,
    &Agent,
    &Document,
    &AgentMessageCheckpoint,
    &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError>;

/// Update the checkpoint metadata of the row that was read.
pub type UpdateCheckpointMetadata<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a Document,
    Document,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// What a repeated checkpoint borrows from the application.
pub struct ReplayFence<S> {
    pub require: RequireCheckpointReplay,
    pub update: UpdateCheckpointMetadata<S>,
}

/// Keep the document that holds the time limit of a turn.
pub type RetainTurnTimeout<S> =
    for<'a> fn(&'a S, &'a mut ClientSession) -> BoxFuture<'a, mongodb::error::Result<()>>;

/// Order an interrupt after the output that was stored since it was prepared.
pub type SequenceInterrupt =
    fn(&Document, &Agent, &AgentConversationMutation) -> Option<Box<AgentConversationMutation>>;

/// Compare a mutation with the stored Agent and the last entry of its log.
pub type ValidateMutation =
    fn(&Agent, u64, &AgentConversationMutation) -> Result<(), SandboxStoreError>;

/// Record which output an interrupt may still pass.
pub type RecordPassedOutput = fn(&Document, &Agent, &Agent, &[AgentLogKind], &mut Document);

/// Validate the preconditions of a mutation in the transaction.
pub type ValidatePreconditions<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a AgentConversationMutation,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// Bind the command, the settings and the queue that belong to a mutation.
pub type BindDomain<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    Option<u64>,
    &'a AgentConversationMutation,
    bool,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<Option<CommandDispatch>>>;

/// Publish on a log without segments.
pub type PublishUnsegmented<S> = for<'a> fn(
    &'a S,
    UnsegmentedPublication<'a>,
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<ConversationReceipt>>;

/// Ask for the suggestions that follow the stored entries.
pub type EnqueueSuggestions<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a [AgentLogEntry],
    &'a mut ClientSession,
) -> BoxFuture<'a, Applied<()>>;

/// What a publication on a segmented log borrows from the application.
pub struct SegmentWork<S> {
    /// Fence the running work, then validate the preconditions.
    pub fence_and_validate: ValidatePreconditions<S>,
    pub validate_mutation: ValidateMutation,
    pub bind_domain: BindDomain<S>,
    pub record_passed_output: RecordPassedOutput,
    /// The lease that a stored checkpoint belongs to.
    pub checkpoint_lease_record: fn(&Document, &str) -> Document,
    pub enqueue_suggestions: EnqueueSuggestions<S>,
}

/// What one publication borrows from the application. All of it runs in the
/// caller's transaction and returns its refusal unchanged.
pub struct ConversationWork<'c, S, P> {
    pub store: AgentLogs<'c, S, P>,
    pub retain_turn_timeout: RetainTurnTimeout<S>,
    pub sequence_interrupt: SequenceInterrupt,
    pub publish_unsegmented: PublishUnsegmented<S>,
    pub notice_publication: Option<&'c dyn NoticePublicationSink>,
    pub segments: SegmentWork<S>,
}

// formal: blocked — Read the Agent row in the exclusive transaction and report an absent one. | MongoDB driver | The driver answers the read. | agent_log_conversation::an_absent_agent_is_reported
async fn read_agent_row<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<Document> {
    scope
        .find_agent(store.agents, doc! {"_id": id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(|| SandboxStoreError::NotFound.into())
}

// formal: core — Fence the owner of this Agent only under its own token. | MongoDB transaction | The application writes the fence. | agent_log_segments::conversation::rules::writer_fence
pub async fn fence_checkpoint_writer<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    ownership: &WriterOwnership<A>,
    id: &AgentId,
    owner: Option<&OwnershipToken>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<()> {
    let token = owner.map(|owner| owner.agent_id.as_str());
    match (writer_fence(ownership.owned, token, id.as_str()), owner) {
        (WriterFence::Unowned, _) => Ok(()),
        (WriterFence::Held, Some(owner)) => {
            (ownership.fence)(store.application, owner, scope.session()).await
        }
        _ => Err(SandboxStoreError::Conflict.into()),
    }
}

// formal: core — Read the Agent with its checkpoint, and fence a repeated update against preemption. | MongoDB transaction and BSON | The application compares the repeated update with its authority. | agent_log_segments::conversation::rules::answers_replay
pub async fn read_and_fence_checkpoint<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    fence: &ReplayFence<A>,
    id: &AgentId,
    authority: Option<ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<(Document, Agent, Option<AgentMessageCheckpoint>)> {
    let row = read_agent_row(store, id, scope).await?;
    let checkpoint = read_checkpoint(&row)?;
    let actual = P::read_agent(&row)?;
    let stored = checkpoint.as_ref().map(|saved| saved.update_id.as_str());
    let answers = answers_replay(authority.is_some(), stored, next.update_id.as_str());
    if let (true, Some(authority), Some(saved)) = (answers, authority, &checkpoint) {
        (fence.require)(authority, &actual, &row, saved, next)?;
        // A write to this Agent serializes a replay acknowledgement with preemption.
        (fence.update)(
            store.application,
            &actual,
            &row,
            doc! {"$inc": {"agent_message_replay_fence": 1_i64}},
            scope.session(),
        )
        .await?;
    }
    Ok((row, actual, checkpoint))
}

// formal: core — Refuse a publication that its source may not make now, then hand it to the writer of its log format. | MongoDB transaction and domain validation | The domain function decides the turn timeout. Also decided by agent_log_segments::conversation::rules::publication_open, agent_log_segments::conversation::rules::uses_segments. | agent_log_segments::conversation::rules::source_plan
pub async fn apply<A: Sync, P: ReadPort>(
    mut source: PublicationSource<'_>,
    work: &ConversationWork<'_, A, P>,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<ConversationReceipt> {
    let store = work.store;
    let plan = source_plan(&source);
    if mutation.agent.conversation.turn_timeout.is_some() {
        (work.retain_turn_timeout)(store.application, scope.session())
            .await
            .map_err(TransactionLogError::Driver)?;
    }
    let row = match &mut source {
        // Read and validated by the live recorder in this same transaction.
        PublicationSource::Live(row) => std::mem::take(*row),
        _ => read_agent_row(store, &mutation.agent.id, scope).await?,
    };
    let current = P::read_agent(&row)?;
    let sequenced = if plan.conversation {
        (work.sequence_interrupt)(&row, &current, mutation)
    } else {
        None
    };
    let mutation = sequenced.as_deref().unwrap_or(mutation);
    if !publication_open(plan.during_restart, current.status) {
        return Err(SandboxStoreError::Conflict.into());
    }
    if plan.ordinary {
        turn_timeout::validate_ordinary_publication(&current, mutation)?;
    }
    let required = || checkpoint.ok_or(SandboxStoreError::Conflict);
    let installed = match plan.installs {
        InstalledCheckpoint::Carried => None,
        InstalledCheckpoint::Live => Some(Publication::Live(required()?)),
        InstalledCheckpoint::Settlement => Some(Publication::Settlement(required()?)),
    };
    let before = work.notice_publication.map(|_| AgentNoticeBefore {
        id: current.id.clone(),
        owner: current.owner.clone(),
        status: current.status,
    });
    let receipt = if !uses_segments(read_format(&row)?.is_some(), adoption.is_some()) {
        let publication = UnsegmentedPublication {
            conversation: plan.conversation,
            observed: (current, row),
            mutation,
            capacity,
            checkpoint: installed,
            finishes_text: checkpoint.is_none(),
        };
        (work.publish_unsegmented)(store.application, publication, scope.session())
            .await?
    } else {
        Box::pin(apply_segmented(
            work,
            mutation,
            capacity,
            checkpoint,
            adoption,
            scope,
            (row, current, installed),
        ))
        .await?
    };
    if let (Some(sink), Some(before)) = (work.notice_publication, before) {
        sink.stage(
            scope.session(),
            NoticePublication::AgentLogs {
                before,
                after: &receipt.agent,
                new_entries: &receipt.logs,
            },
        )
        .await
        .map_err(TransactionLogError::Driver)?;
    }
    Ok(receipt)
}

// Keep the two format implementations in separate futures. A legacy call must
// not reserve the segmented planner's temporary stack frames while it polls.
// formal: core — Settle capacity only for entries that fit no normal segment, then bind the domain work and publish. | MongoDB transaction, BSON and domain validation | The domain functions validate the mutation and the captured proof. Also decided by agent_log_segments::conversation::rules::batch_capacity. | agent_log_segments::conversation::rules::capacity_answer
async fn apply_segmented<A: Sync, P: ReadPort>(
    work: &ConversationWork<'_, A, P>,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    source: (Document, Agent, Option<Publication<'_>>),
) -> Applied<ConversationReceipt> {
    let (row, current, installed) = source;
    let (store, work) = (work.store, &work.segments);
    let captured = Box::pin(capture::capture_transaction_row(
        store,
        &current,
        &row,
        scope,
        ScanCaller::Other,
    ))
    .await?;
    (work.fence_and_validate)(store.application, &current, mutation, scope.session()).await?;
    if let Some(proof) = capacity {
        proof.validate_snapshot(&current, read_checkpoint(&row)?.as_ref())?;
        // A closed rollover gate is uncertainty, never deterministic capacity.
        // Only a batch that cannot fit a fresh normal segment permits settlement.
        let probe = needs_normal_rollover(
            captured.active_head(),
            proof.refused(),
            current.conversation.active_turn,
        );
        match (capacity_answer(capacity_probe(&probe)), probe) {
            (CapacityAnswer::Settle, _) => {}
            (CapacityAnswer::Failed, Err(error)) => return Err(error.into()),
            _ => return Err(SandboxStoreError::Conflict.into()),
        }
    } else {
        (work.validate_mutation)(&current, captured.through(), mutation)?;
    }
    cleanup_admission::require(&row, &current, mutation)?;
    let prepared = prepare_mutation(&row, &current, mutation, checkpoint)?;
    let effective = prepared.effective();
    let command_dispatch = (work.bind_domain)(
        store.application,
        &current,
        captured.projection().latest_turn,
        effective,
        capacity.is_some(),
        scope.session(),
    )
    .await?;
    let operation = identity(effective, capacity.is_some(), checkpoint)?;
    let mut fields = agent_replacement_fields(&effective.agent)?;
    (work.record_passed_output)(
        &row,
        &current,
        &effective.agent,
        &effective.agent_logs,
        &mut fields,
    );
    if let Some(value) = installed {
        value.install(&row, &mut fields, work.checkpoint_lease_record)?;
    } else {
        carry_fields(&row, &current, &effective.agent, &mut fields)?;
    }
    let recorded = Box::pin(writer_commit::publish_prepared(
        store,
        scope,
        &captured,
        PublicationInput {
            operation: &operation,
            current: &current,
            next: &effective.agent,
            logs: &prepared.logs,
            capacity: batch_capacity(capacity.is_some(), prepared.spliced()),
            result_digest: result_digest(effective, checkpoint)?,
        },
        AggregateUpdate {
            filter: doc! {"_id": current.id.as_str()},
            fields,
        },
        adoption.map(|value| (&value.bootstrap, &value.admission)),
    ))
    .await?;
    (work.enqueue_suggestions)(
        store.application,
        &effective.agent,
        &prepared.logs,
        scope.session(),
    )
    .await?;
    Ok(ConversationReceipt {
        segmented: Some(recorded),
        command_dispatch,
        agent: effective.agent.clone(),
        logs: prepared.logs,
    })
}

// formal: blocked — Tell a full segment from every other answer of the planner. | layer2_core SandboxStoreError | The error type of the application has no specification here. | agent_log_conversation::only_a_full_segment_is_a_capacity_answer
pub fn capacity_probe(probe: &Result<bool, SandboxStoreError>) -> CapacityProbe {
    match probe {
        Ok(_) => CapacityProbe::Fits,
        Err(SandboxStoreError::AgentLogCapacityExceeded) => CapacityProbe::Exceeded,
        Err(_) => CapacityProbe::Failed,
    }
}

/// The mutation that is stored, with the finished text of a closed turn.
pub struct PreparedMutation<'a> {
    original: &'a AgentConversationMutation,
    derived: Option<AgentConversationMutation>,
    pub logs: Vec<AgentLogEntry>,
}

impl PreparedMutation<'_> {
    // formal: no decision — Return the finished mutation, or the original without one.
    pub fn effective(&self) -> &AgentConversationMutation {
        self.derived.as_ref().unwrap_or(self.original)
    }

    // formal: no decision — Return whether the text was finished.
    pub fn spliced(&self) -> bool {
        self.derived.is_some()
    }
}

/// Number the entries of a mutation after the last stored one.
// formal: core — Give each entry the sequence after the one before it. | AgentLogEntry | The entries keep their order and their time. | conversation_terminal_text::rules::next_sequence
pub fn conversation_logs(
    mutation: &AgentConversationMutation,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let mut seq = mutation.expected_last_seq;
    let mut entries = Vec::with_capacity(mutation.agent_logs.len());
    for kind in &mutation.agent_logs {
        seq = next_sequence(seq).ok_or(SandboxStoreError::SequenceConflict)?;
        entries.push(AgentLogEntry {
            agent_id: mutation.agent.id.clone(),
            seq,
            appended_at: mutation.appended_at.clone(),
            kind: kind.clone(),
        });
    }
    Ok(entries)
}

// formal: core — Store another mutation only when finishing the published text has added entries. | BSON and AgentLogEntry | The domain function finishes the text of the stored checkpoint. | agent_log_segments::conversation::rules::text_was_finished
pub fn prepare_mutation<'a>(
    row: &Document,
    current: &Agent,
    mutation: &'a AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<PreparedMutation<'a>, SandboxStoreError> {
    let mut logs = conversation_logs(mutation)?;
    let mut derived = None;
    if checkpoint.is_none() {
        let mut next = mutation.agent.clone();
        let count = logs.len();
        finish_published_text(row, current, &mut next, &mut logs)?;
        if text_was_finished(count, logs.len()) {
            let mut output = mutation.clone();
            output.agent = next;
            output.agent_logs = logs.iter().map(|entry| entry.kind.clone()).collect();
            derived = Some(output);
        }
    }
    Ok(PreparedMutation {
        original: mutation,
        derived,
        logs,
    })
}

/// The operation key and the digest of everything that the publication was asked to store.
// formal: core — Name the publication by its expected Agent and digest the whole request. | Serde and SHA-256 | Write the two numbers of the rule into the key and digest its fields unchanged. | agent_log_segments::conversation::rules::publication_request
pub fn identity(
    mutation: &AgentConversationMutation,
    capacity: bool,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<PublicationIdentity, SandboxStoreError> {
    let ((revision, last_seq), requested) = publication_request(PublicationRequest {
        agent: &mutation.agent,
        logs: &mutation.agent_logs,
        claim: &mutation.command_claim,
        revision: mutation.expected_agent_revision,
        last_seq: mutation.expected_last_seq,
        generation: mutation.runtime_generation,
        appended_at: &mutation.appended_at,
        capacity,
        checkpoint,
    });
    Ok(PublicationIdentity {
        key: format!("conversation:{revision}:{last_seq}"),
        fingerprint: publication::request_digest(&requested)?,
        appended_at: mutation.appended_at.clone(),
    })
}

// formal: no decision — Digest what the publication stores.
pub fn result_digest(
    mutation: &AgentConversationMutation,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<Binary, SandboxStoreError> {
    publication::result_digest(&(
        &mutation.agent,
        &mutation.agent_logs,
        &mutation.command_claim,
        checkpoint,
    ))
}

/// A repeated checkpoint on a segmented log needs the receipt of its own publication.
// formal: core — Read the Agent and the receipt only as far as the proof needs them. | MongoDB transaction and BSON | The shared readback compares the receipt with the whole publication. | agent_log_segments::conversation::rules::replay_proof
pub(super) async fn require_replay<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    mutation: Option<&AgentConversationMutation>,
    checkpoint: &AgentMessageCheckpoint,
    capacity: bool,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Applied<()> {
    let mut facts = ReplayFacts {
        mutation: mutation.is_some(),
        segmented: None,
        outcome: None,
    };
    let (ReplayProof::Open, Some(mutation)) = (replay_proof(&facts), mutation) else {
        return Ok(());
    };
    let row = read_agent_row(store, &mutation.agent.id, scope).await?;
    facts.segmented = Some(read_format(&row)?.is_some());
    let ReplayProof::Open = replay_proof(&facts) else {
        return Ok(());
    };
    let operation = identity(mutation, capacity, Some(checkpoint))?;
    let logs = conversation_logs(mutation)?;
    let digest = result_digest(mutation, Some(checkpoint))?;
    let outcome = writer_readback::reconcile_transaction(
        store,
        &operation,
        &mutation.agent,
        &logs,
        &digest,
        scope.session(),
    )
    .await?;
    facts.outcome = Some(&outcome);
    let ReplayProof::Proved = replay_proof(&facts) else {
        let missing = "checkpoint has no exact original segmented publication receipt";
        return Err(SandboxStoreError::Unavailable(missing.into()).into());
    };
    Ok(())
}
