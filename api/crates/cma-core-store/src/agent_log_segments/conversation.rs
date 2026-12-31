//! Ordinary publication in the root's exclusive snapshot transaction.
//! The domain work that the application lends here never starts, restarts,
//! commits or aborts a transaction.
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandDispatch, CommandLane},
        store::{
            AgentConversationCapacitySettlement, AgentConversationMutation, AgentMessageCheckpoint,
            AgentReopenGuard, SandboxStoreError,
        },
        turn_timeout, Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Binary, Document},
    ClientSession, Collection,
};

use super::{
    capture::{self, CaptureScope},
    publication::{self, PublicationIdentity},
    read_format,
    read_observation::ReadPort as _,
    writer_commit::{self, AggregateUpdate, PublicationInput, PublicationStore, Recorded},
    writer_plan::needs_normal_rollover,
    writer_readback,
    writer_reconcile::Outcome,
    TransactionLogError,
};
use crate::{
    cleanup_admission,
    conversation_checkpoint_storage::{
        carry_fields, finish_published_text, read as read_checkpoint, Publication,
    },
    conversation_terminal_text::rules::next_sequence,
};

pub mod adoption;
pub mod checkpoint;
pub mod retirement;
#[doc(hidden)]
pub mod rules;
use rules::{
    answers_replay, batch_capacity, capacity_answer, publication_open, replay_proof, source_plan,
    text_was_finished, uses_segments, writer_fence, CapacityAnswer, CapacityProbe,
    InstalledCheckpoint, ReplayFacts, ReplayProof, WriterFence,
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

/// The domain work that the application lends to one publication. All of it
/// runs in the caller's transaction and returns its refusal unchanged.
pub trait ConversationStore: PublicationStore {
    /// Whether this process may prepare an adoption.
    fn adopts_segments(&self) -> bool;
    /// Whether Agents have one owning member here.
    fn owns_agents(&self) -> bool;
    fn command_orders(&self) -> &Collection<Document>;
    fn fence_owner<'a>(
        &'a self,
        owner: &'a OwnershipToken,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    /// Read the owner without a write that would block its renewal.
    fn require_owner<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    fn retain_turn_timeout<'a>(
        &'a self,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, mongodb::error::Result<()>>;
    /// Order an interrupt after the output that was stored since it was prepared.
    fn sequence_interrupt(
        row: &Document,
        current: &Agent,
        mutation: &AgentConversationMutation,
    ) -> Option<Box<AgentConversationMutation>>;
    /// Record which output an interrupt may still pass.
    fn record_passed_output(
        row: &Document,
        before: &Agent,
        after: &Agent,
        logs: &[AgentLogKind],
        fields: &mut Document,
    );
    fn validate_mutation(
        current: &Agent,
        last: u64,
        mutation: &AgentConversationMutation,
    ) -> Result<(), SandboxStoreError>;
    fn validate_preconditions<'a>(
        &'a self,
        current: &'a Agent,
        mutation: &'a AgentConversationMutation,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    /// Fence the running work, then validate the same preconditions.
    fn fence_and_validate<'a>(
        &'a self,
        current: &'a Agent,
        mutation: &'a AgentConversationMutation,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    fn bind_domain<'a>(
        &'a self,
        current: &'a Agent,
        latest_turn: Option<u64>,
        mutation: &'a AgentConversationMutation,
        capacity: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<Option<CommandDispatch>>>;
    fn publish_unsegmented<'a>(
        &'a self,
        publication: UnsegmentedPublication<'a>,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<ConversationReceipt>>;
    fn enqueue_suggestions<'a>(
        &'a self,
        agent: &'a Agent,
        logs: &'a [AgentLogEntry],
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    /// The lease that a stored checkpoint belongs to.
    fn checkpoint_lease_record(row: &Document, update: &str) -> Document;
    fn require_checkpoint_replay(
        authority: ReplayAuthority<'_>,
        actual: &Agent,
        row: &Document,
        saved: &AgentMessageCheckpoint,
        next: &AgentMessageCheckpoint,
    ) -> Result<(), SandboxStoreError>;
    fn replay(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError>;
    /// The same, but only for a checkpoint that has reached the anchor.
    fn replay_at_anchor(
        stored: Option<&AgentMessageCheckpoint>,
        next: &AgentMessageCheckpoint,
    ) -> Result<Option<AgentUpdateOutcome>, SandboxStoreError>;
    fn update_checkpoint_metadata<'a>(
        &'a self,
        current: &'a Agent,
        row: &'a Document,
        update: Document,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    /// Write the checkpoint against the row that was read, or against the present one.
    fn write_checkpoint<'a>(
        &'a self,
        current: &'a Agent,
        row: Option<&'a Document>,
        checkpoint: &'a AgentMessageCheckpoint,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    fn fence_reopened<'a>(
        &'a self,
        agent: &'a Agent,
        guard: &'a AgentReopenGuard,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    fn preserve_capacity_prefix<'a>(
        &'a self,
        row: &'a Document,
        proof: &'a AgentConversationCapacitySettlement,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    /// Settle the interrupt of a closed turn, then the response that completed it.
    fn settle_closed_turn<'a>(
        &'a self,
        previous: &'a Agent,
        completed: Option<u64>,
        receipt: &'a ConversationReceipt,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
    fn write_settled_command<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        expected_revision: u64,
        lane: &'a CommandLane,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Applied<()>>;
}

// formal: blocked — Read the Agent row in the exclusive transaction and report an absent one. | MongoDB driver | The driver answers the read. | agent_log_conversation::an_absent_agent_is_reported
async fn read_agent_row<S: ConversationStore>(
    store: &S,
    id: &AgentId,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<Document> {
    scope
        .find_agent(store.agents(), doc! {"_id": id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or_else(|| SandboxStoreError::NotFound.into())
}

// formal: core — Fence the owner of this Agent only under its own token. | MongoDB transaction | The application writes the fence. | agent_log_segments::conversation::rules::writer_fence
pub async fn fence_checkpoint_writer<S: ConversationStore>(
    store: &S,
    id: &AgentId,
    owner: Option<&OwnershipToken>,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<()> {
    let token = owner.map(|owner| owner.agent_id.as_str());
    match (writer_fence(store.owns_agents(), token, id.as_str()), owner) {
        (WriterFence::Unowned, _) => Ok(()),
        (WriterFence::Held, Some(owner)) => store.fence_owner(owner, scope.session()).await,
        _ => Err(SandboxStoreError::Conflict.into()),
    }
}

// formal: core — Read the Agent with its checkpoint, and fence a repeated update against preemption. | MongoDB transaction and BSON | The application compares the repeated update with its authority. | agent_log_segments::conversation::rules::answers_replay
pub async fn read_and_fence_checkpoint<S: ConversationStore>(
    store: &S,
    id: &AgentId,
    authority: Option<ReplayAuthority<'_>>,
    next: &AgentMessageCheckpoint,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<(Document, Agent, Option<AgentMessageCheckpoint>)> {
    let row = read_agent_row(store, id, scope).await?;
    let checkpoint = read_checkpoint(&row)?;
    let actual = S::Reads::read_agent(&row)?;
    let stored = checkpoint.as_ref().map(|saved| saved.update_id.as_str());
    let answers = answers_replay(authority.is_some(), stored, next.update_id.as_str());
    if let (true, Some(authority), Some(saved)) = (answers, authority, &checkpoint) {
        S::require_checkpoint_replay(authority, &actual, &row, saved, next)?;
        // A write to this Agent serializes a replay acknowledgement with preemption.
        store
            .update_checkpoint_metadata(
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
pub async fn apply<S: ConversationStore>(
    mut source: PublicationSource<'_>,
    store: &S,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<ConversationReceipt> {
    let plan = source_plan(&source);
    if mutation.agent.conversation.turn_timeout.is_some() {
        store
            .retain_turn_timeout(scope.session())
            .await
            .map_err(TransactionLogError::Driver)?;
    }
    let row = match &mut source {
        // Read and validated by the live recorder in this same transaction.
        PublicationSource::Live(row) => std::mem::take(*row),
        _ => read_agent_row(store, &mutation.agent.id, scope).await?,
    };
    let current = S::Reads::read_agent(&row)?;
    let sequenced = if plan.conversation {
        S::sequence_interrupt(&row, &current, mutation)
    } else {
        None
    };
    let mutation = sequenced.as_deref().unwrap_or(mutation);
    if !publication_open(
        plan.during_restart,
        current.status == AgentStatus::Restarting,
    ) {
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
    if !uses_segments(read_format(&row)?.is_some(), adoption.is_some()) {
        let publication = UnsegmentedPublication {
            conversation: plan.conversation,
            observed: (current, row),
            mutation,
            capacity,
            checkpoint: installed,
            finishes_text: checkpoint.is_none(),
        };
        return store
            .publish_unsegmented(publication, scope.session())
            .await;
    }
    Box::pin(apply_segmented(
        store,
        mutation,
        capacity,
        checkpoint,
        adoption,
        scope,
        (row, current, installed),
    ))
    .await
}

// Keep the two format implementations in separate futures. A legacy call must
// not reserve the segmented planner's temporary stack frames while it polls.
// formal: core — Settle capacity only for entries that fit no normal segment, then bind the domain work and publish. | MongoDB transaction, BSON and domain validation | The domain functions validate the mutation and the captured proof. Also decided by agent_log_segments::conversation::rules::batch_capacity. | agent_log_segments::conversation::rules::capacity_answer
async fn apply_segmented<S: ConversationStore>(
    store: &S,
    mutation: &AgentConversationMutation,
    capacity: Option<&AgentConversationCapacitySettlement>,
    checkpoint: Option<&AgentMessageCheckpoint>,
    adoption: Option<&adoption::Prepared>,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
    source: (Document, Agent, Option<Publication<'_>>),
) -> Applied<ConversationReceipt> {
    let (row, current, installed) = source;
    let captured = Box::pin(capture::capture_transaction_row(
        store,
        &current,
        &row,
        scope,
        S::OTHER,
    ))
    .await?;
    store
        .fence_and_validate(&current, mutation, scope.session())
        .await?;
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
        S::validate_mutation(&current, captured.through(), mutation)?;
    }
    cleanup_admission::require(&row, &current, mutation)?;
    let prepared = prepare_mutation(&row, &current, mutation, checkpoint)?;
    let effective = prepared.effective();
    let command_dispatch = store
        .bind_domain(
            &current,
            captured.projection().latest_turn,
            effective,
            capacity.is_some(),
            scope.session(),
        )
        .await?;
    let operation = identity(effective, capacity.is_some(), checkpoint)?;
    let mut fields = S::replacement_fields(&effective.agent)?;
    S::record_passed_output(
        &row,
        &current,
        &effective.agent,
        &effective.agent_logs,
        &mut fields,
    );
    if let Some(value) = installed {
        value.install(&row, &mut fields, S::checkpoint_lease_record)?;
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
    store
        .enqueue_suggestions(&effective.agent, &prepared.logs, scope.session())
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
// formal: no decision — Name the publication by its expected Agent and digest the whole request.
pub fn identity(
    mutation: &AgentConversationMutation,
    capacity: bool,
    checkpoint: Option<&AgentMessageCheckpoint>,
) -> Result<PublicationIdentity, SandboxStoreError> {
    Ok(PublicationIdentity {
        key: format!(
            "conversation:{}:{}",
            mutation.expected_agent_revision, mutation.expected_last_seq
        ),
        fingerprint: publication::request_digest(&(
            &mutation.agent,
            &mutation.agent_logs,
            &mutation.command_claim,
            mutation.expected_agent_revision,
            mutation.expected_last_seq,
            mutation.runtime_generation,
            &mutation.appended_at,
            capacity,
            checkpoint,
        ))?,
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
pub(super) async fn require_replay<S: ConversationStore>(
    store: &S,
    mutation: Option<&AgentConversationMutation>,
    checkpoint: &AgentMessageCheckpoint,
    capacity: bool,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
) -> Applied<()> {
    let mut facts = ReplayFacts {
        mutation: mutation.is_some(),
        segmented: None,
        recorded: None,
    };
    let (ReplayProof::Open, Some(mutation)) = (replay_proof(facts), mutation) else {
        return Ok(());
    };
    let row = read_agent_row(store, &mutation.agent.id, scope).await?;
    facts.segmented = Some(read_format(&row)?.is_some());
    let ReplayProof::Open = replay_proof(facts) else {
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
    facts.recorded = Some(matches!(outcome, Outcome::Recorded(_)));
    let ReplayProof::Proved = replay_proof(facts) else {
        let missing = "checkpoint has no exact original segmented publication receipt";
        return Err(SandboxStoreError::Unavailable(missing.into()).into());
    };
    Ok(())
}
