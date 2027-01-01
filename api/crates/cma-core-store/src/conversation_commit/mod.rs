//! Commit one change of a conversation. Only an attempt that wrote nothing starts again. A commit
//! without an answer is read back at its own time and never written again.

use std::convert::Infallible;

use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};
use cma_operation_runner::agent_ownership::{
    member_admission::{admit_session, store_deadline, AdmittedOpenError, MemberAdmission},
    remaining_ns,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{execution_owner, OwnershipToken},
    sandbox::{
        agent_io::InterruptBindReject,
        store::{AgentConversationMutation, AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentLogEntry, AgentUpdateOutcome,
    },
    AgentId,
};
use mongodb::{bson::Timestamp, error::Error, Client};
use std::future::Future;
use tokio::time::Instant;

use crate::{
    agent_log_segments::{
        conversation::{
            adoption::{self, PreflightWork, Prepared},
            checkpoint::{
                rules::{authority_plan, reanchors},
                Authority, CheckpointWork,
            },
            ConversationReceipt, ReplayAuthority, WriterOwnership,
        },
        log_store::{agent_database, AgentLogs},
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
        writer_plan::ensure_append_batch_size,
        TransactionLogError,
    },
    agent_output_telemetry::{
        inherit_commands,
        terminal::{commit_confirmed, commit_is_observed, commit_started},
    },
    checkpoint_publication::rules::{
        checkpoint_attempt_next, CheckpointAttemptEnd, CheckpointAttemptNext,
    },
    checkpoint_replay_authority::readback::{require_checkpoint_writer, CheckpointReadBack},
    conversation_admission::require_current,
    conversation_interrupt_timing::{classify_write_admission, Stage, Timing},
    conversation_publication::TurnPublicationPort,
    conversation_receipt_replay::readback::LedgerError,
    reconciliation_wait::wait_for_reconciliation,
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        publication::commit_observed, run_admitted, with_member_permit, AdmittedTransaction,
        GuardedSession, GuardedTerminal as _,
    },
    CoreStore,
};

mod capacity;
mod changes;
mod diagnostics;
#[doc(hidden)]
pub mod rules;
pub use capacity::{commit_capacity, settle_within};
use changes::{Change, CheckpointChange, ConversationChange, Failure, LocalGuards};
pub use diagnostics::{conflicting_operation, ended_turn, writer_name};
use rules::{answer_needs_proof, checkpoint_adopts, names_unpublished, queue_open};

type Applied<T> = Result<T, TransactionLogError>;

/// What keeps other writers of this process back until it is dropped. It borrows only the store.
pub type Held<'s> = Box<dyn Send + 's>;

/// What a commit takes from the process that runs it: its steps for the publication, its local locks
/// and permits, and its notices. Nothing here starts, commits or aborts a transaction.
pub trait ConversationCommitPort: TurnPublicationPort + Clone + Send + 'static {
    type Reads: ReadPort;

    /// The steps of a checkpoint and of its publication.
    fn checkpoint_work(&self) -> CheckpointWork<'_, Self, Self::Reads>;
    /// Whether this process adopts segments, and the steps before it does.
    fn adoption_work(&self) -> (bool, PreflightWork<Self>);
    fn writer_ownership(&self) -> WriterOwnership<Self>;
    fn ledger_error(&self) -> LedgerError;
    /// The local permits for writes to member rows.
    fn member_admission(&self) -> Option<&MemberAdmission>;
    /// The member whose permit the running work needs for this Agent.
    fn owner_member(&self, agent: &AgentId) -> Option<String>;
    fn prepare_log<'a>(&'a self, agent: &'a AgentId) -> BoxFuture<'a, ()>;
    fn lock_writer<'a, 's: 'a>(&'s self, agent: &'a AgentId) -> BoxFuture<'a, Held<'s>>;
    fn lock_platform<'a, 's: 'a>(
        &'s self,
        mutation: &'a AgentConversationMutation,
    ) -> BoxFuture<'a, Held<'s>>;
    /// Tell this process about a change that is certainly stored. It is told once.
    fn announce(&self, stored: StoredChange<'_>);
}

/// A change that is certainly stored.
#[derive(Clone, Copy)]
pub struct StoredChange<'a> {
    pub agent: &'a Agent,
    pub previous_revision: u64,
    pub logs: &'a [AgentLogEntry],
    /// The first entry that ends a turn.
    pub ended: Option<&'a AgentLogEntry>,
    pub writer: &'static str,
    /// Whether its commit was answered, or the change was read back.
    pub confirmation: &'static str,
}

/// A checkpoint that replaces the one that the caller has read.
pub struct CheckpointCommit {
    pub current: Agent,
    pub previous: Option<AgentMessageCheckpoint>,
    pub next: AgentMessageCheckpoint,
    pub mutation: Option<AgentConversationMutation>,
    pub authority: Authority,
}

type End<W> = CheckpointAttemptEnd<Infallible, SandboxStoreError, Error, Timestamp, W>;
type Next<W> = CheckpointAttemptNext<Infallible, SandboxStoreError, Error, Timestamp, W>;

/// What the sent attempt has written. An unknown commit keeps its error and its time.
struct Sent<W> {
    written: W,
    unknown: Option<(Error, Timestamp)>,
}

/// Who writes, and until when the queue of its command waits.
struct Writer<'a> {
    client: &'a Client,
    admission: Option<&'a MemberAdmission>,
    member: Option<String>,
    operation: &'static str,
    queue: QueueDeadline,
    mutation: Option<&'a AgentConversationMutation>,
}

/// When the queue gives up the command of a write. None for a write that no queue waits for.
#[derive(Clone, Copy)]
struct QueueDeadline(Option<Instant>);

impl QueueDeadline {
    // formal: no decision — Ask for the deadline of the command that this write binds.
    fn of(mutation: &AgentConversationMutation) -> Self {
        let claim = mutation.command_claim.as_ref();
        Self(claim.and_then(|claim| InterruptBindReject::bind_deadline(claim.command_id.as_str())))
    }

    /// Whether the queue has given up. The first such answer is recorded for the command.
    // formal: core — Compare the rest of the time of the queue with the present clock. | Tokio clock | remaining_ns gives the exact rest. | conversation_commit::rules::queue_open
    fn ended(self) -> bool {
        let rest = self.0.map(|end| remaining_ns(end, Instant::now()));
        InterruptBindReject::QueueExpired.when(!queue_open(rest))
    }

    /// Wait for a permit no longer than the queue waits.
    // formal: core — Take the end of the queue when it has given up by this deadline. | Tokio clock | remaining_ns gives the exact rest. | conversation_commit::rules::queue_open
    fn bound(self, deadline: Instant) -> Instant {
        match self.0 {
            Some(end) if !queue_open(Some(remaining_ns(end, deadline))) => end,
            _ => deadline,
        }
    }
}

/// Write one change of a conversation, and answer with its log entries.
// The future is built on the heap before the caller polls it. It is large in debug builds.
// formal: no decision — Box the write.
pub fn commit_conversation<A: ConversationCommitPort>(
    application: &A,
    mutation: AgentConversationMutation,
) -> BoxFuture<'_, Result<Vec<AgentLogEntry>, SandboxStoreError>> {
    Box::pin(async move {
        let (operation, mut timing) =
            classify_write_admission(mutation.command_claim.as_ref(), mutation.agent_logs.first());
        let result = write_conversation(application, &mutation, operation, &mut timing).await;
        timing.finish(&result);
        result
    })
}

// formal: blocked — Take the local locks once, write the change and announce it once. | Awaited MongoDB driver and Tokio | repeat decides which attempt is the last, and only a commit without an answer is read back. | conversation_commit::a_conversation_is_committed_in_one_order
async fn write_conversation<A: ConversationCommitPort>(
    application: &A,
    mutation: &AgentConversationMutation,
    operation: &'static str,
    timing: &mut Timing<'_>,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let name = writer_name(mutation);
    ensure_append_batch_size(mutation.agent_logs.len())?;
    let queue = QueueDeadline::of(mutation);
    if queue.ended() {
        return Err(SandboxStoreError::Conflict);
    }
    let id = &mutation.agent.id;
    application.prepare_log(id).await;
    timing.enter(Stage::AgentWrites);
    let _writer = application.lock_writer(id).await;
    timing.enter(Stage::PlatformGuard);
    let _platform = application.lock_platform(mutation).await;
    timing.enter(Stage::Adoption);
    let store = application.checkpoint_work().publication.store;
    let (adopts, steps) = application.adoption_work();
    let adoption = prepare_adoption(store, mutation, None, adopts, &steps).await?;
    timing.enter(Stage::MemberAdmission);
    let writer = Writer {
        client: store.client,
        admission: application.member_admission(),
        member: application.owner_member(id),
        operation,
        queue,
        mutation: Some(mutation),
    };
    let mut change = ConversationChange {
        application,
        mutation,
        adoption: adoption.as_ref(),
        timing: &mut *timing,
    };
    let (Sent { written, unknown }, _) = repeat(&mut change, &writer).await?;
    // Both publication paths validate the new revision as the expected revision plus one.
    let previous_revision = mutation.expected_agent_revision;
    let Some((error, at)) = unknown else {
        application.announce(stored_conversation(
            &written,
            previous_revision,
            name,
            "committed",
        ));
        return Ok(written.logs);
    };
    let application = application.clone();
    let found = async move {
        let store = application.checkpoint_work().publication.store;
        let core = CoreStore::new(agent_database(store));
        let ledger_error = application.ledger_error();
        if !core
            .receipt_is_stored_at(store, &written, Some(at), ledger_error)
            .await?
        {
            return Ok(None);
        }
        application.announce(stored_conversation(
            &written,
            previous_revision,
            name,
            "reconciled",
        ));
        Ok(Some(written.logs))
    };
    read_back(ConversationChange::<A>::CONTEXT, error, Box::pin(found)).await
}

// formal: no decision — Name a stored conversation write to the notices.
fn stored_conversation<'a>(
    receipt: &'a ConversationReceipt,
    previous_revision: u64,
    writer: &'static str,
    confirmation: &'static str,
) -> StoredChange<'a> {
    StoredChange {
        agent: &receipt.agent,
        previous_revision,
        logs: &receipt.logs,
        ended: ended_turn(&receipt.logs),
        writer,
        confirmation,
    }
}

/// Store one checkpoint with the change that it describes, and answer with its outcome.
// The future is built on the heap before the caller polls it. It is large in debug builds.
// formal: no decision — Box the write.
pub fn commit_checkpoint<A: ConversationCommitPort>(
    application: &A,
    commit: CheckpointCommit,
) -> BoxFuture<'_, Result<AgentUpdateOutcome, SandboxStoreError>> {
    Box::pin(write_checkpoint(application, commit))
}

// formal: core — Prepare an adoption only for the live recorder, store the checkpoint and announce its entries once. | Awaited MongoDB driver and Tokio | repeat decides which attempt is the last, and only a commit without an answer is read back. Also decided by agent_log_segments::conversation::checkpoint::rules::authority_plan, agent_log_segments::conversation::checkpoint::rules::reanchors. | conversation_commit::rules::checkpoint_adopts
async fn write_checkpoint<A: ConversationCommitPort>(
    application: &A,
    commit: CheckpointCommit,
) -> Result<AgentUpdateOutcome, SandboxStoreError> {
    commit.next.validate()?;
    let owner = execution_owner();
    let (id, mutation) = (&commit.current.id, commit.mutation.as_ref());
    if let Some(mutation) = mutation {
        ensure_append_batch_size(mutation.agent_logs.len())?;
    }
    let held = Some(lock_locally(application, id, mutation).await);
    let store = application.checkpoint_work().publication.store;
    let adoption = match mutation {
        Some(mutation) if checkpoint_adopts(&commit.authority, true) => {
            let (adopts, steps) = application.adoption_work();
            let next = Some(&commit.next);
            prepare_adoption(store, mutation, next, adopts, &steps)
                .await
                .map_err(|error| before_commit(true, error))?
        }
        _ => None,
    };
    let writer = Writer {
        client: store.client,
        admission: application.member_admission(),
        member: writing_member(application, id, owner.as_ref()),
        operation: "agent_checkpoint",
        queue: QueueDeadline(None),
        mutation,
    };
    commit_started();
    let mut change = CheckpointChange {
        application,
        commit: &commit,
        adoption: adoption.as_ref(),
        owner: owner.as_ref(),
        held,
    };
    // The locks of the last attempt are held until its commit is confirmed.
    let (Sent { written, unknown }, _held) = repeat(&mut change, &writer).await?;
    let (outcome, publication) = written;
    let observed = commit_is_observed();
    let Some((error, at)) = unknown else {
        commit_confirmed((outcome.turn_closed && observed).then(Instant::now));
        announce_checkpoint(application, mutation, publication.as_ref(), "committed");
        return Ok(outcome);
    };
    let application = application.clone();
    let found = async move {
        let store = application.checkpoint_work().publication.store;
        let mutation = commit.mutation.as_ref();
        let moved = commit.previous.as_ref().filter(|_| mutation.is_none());
        let moved = moved.and_then(|value| value.reanchored(&commit.current));
        let expected = mutation.map_or(&commit.current, |mutation| &mutation.agent);
        let equal = <AgentMessageCheckpoint as PartialEq>::eq;
        let asked = CheckpointReadBack {
            agent: &commit.current.id,
            expected: authority_plan(&commit.authority)
                .replays
                .then_some(expected),
            next: &commit.next,
            repair_anchor: reanchors(mutation.is_some(), moved.as_ref(), &commit.next, equal),
            capacity: match &commit.authority {
                Authority::Capacity(proof) => Some(proof.as_ref()),
                _ => None,
            },
            publication: publication.as_ref(),
        };
        let core = CoreStore::new(agent_database(store));
        let ledger_error = application.ledger_error();
        let found = core.read_back_checkpoint(store, &asked, at, ledger_error);
        let Some(confirmed) = found.await? else {
            return Ok(None);
        };
        let authority = asked.authority();
        prove_writer(
            &application,
            asked.agent,
            authority,
            owner.as_ref(),
            asked.next,
        )
        .await?;
        let confirmed_at = (observed && confirmed.turn_closed).then(Instant::now);
        announce_checkpoint(&application, mutation, publication.as_ref(), "reconciled");
        Ok(Some((confirmed, confirmed_at)))
    };
    let context = CheckpointChange::<A>::CONTEXT;
    let (confirmed, confirmed_at) = read_back(context, error, Box::pin(found)).await?;
    commit_confirmed(confirmed_at);
    Ok(confirmed)
}

// formal: no decision — Announce the entries of a checkpoint, if it has published some.
fn announce_checkpoint<A: ConversationCommitPort>(
    application: &A,
    mutation: Option<&AgentConversationMutation>,
    publication: Option<&ConversationReceipt>,
    confirmation: &'static str,
) {
    if let (Some(mutation), Some(receipt)) = (mutation, publication) {
        application.announce(StoredChange {
            agent: &receipt.agent,
            previous_revision: mutation.expected_agent_revision,
            logs: &receipt.logs,
            ended: ended_turn(&receipt.logs),
            writer: "message_checkpoint",
            confirmation,
        });
    }
}

// Each of these steps is built on the heap by itself, so that the compiler can follow its borrows.
// formal: no decision — Box the preparation of an adoption.
fn prepare_adoption<'a, A: ConversationCommitPort>(
    store: AgentLogs<'a, A, A::Reads>,
    mutation: &'a AgentConversationMutation,
    next: Option<&'a AgentMessageCheckpoint>,
    adopts: bool,
    steps: &'a PreflightWork<A>,
) -> BoxFuture<'a, Result<Option<Prepared>, SandboxStoreError>> {
    Box::pin(adoption::prepare(store, mutation, next, adopts, steps))
}

type Opened = (GuardedSession, Option<AdmittedTransaction>);

// formal: no decision — Box the opening of a session under the permit of the writer.
fn open_admitted<'a>(
    writer: &'a Writer<'_>,
    deadline: Instant,
) -> BoxFuture<'a, Result<Opened, AdmittedOpenError>> {
    let member = writer.member.as_deref();
    Box::pin(admit_session(
        writer.client,
        writer.admission,
        member,
        deadline,
        writer.operation,
    ))
}

// formal: no decision — Take the lock of the Agent, then the lock of the platform for a change.
async fn lock_locally<'s, A: ConversationCommitPort>(
    application: &'s A,
    agent: &AgentId,
    mutation: Option<&AgentConversationMutation>,
) -> LocalGuards<'s> {
    let writer = application.lock_writer(agent).await;
    let platform = match mutation {
        Some(mutation) => Some(application.lock_platform(mutation).await),
        None => None,
    };
    (writer, platform)
}

// formal: no decision — Name the owner of the running work, or the member that the process names.
fn writing_member<A: ConversationCommitPort>(
    application: &A,
    agent: &AgentId,
    owner: Option<&OwnershipToken>,
) -> Option<String> {
    owner
        .map(|owner| owner.instance_id.clone())
        .or_else(|| application.owner_member(agent))
}

/// Write the change until one attempt was sent or refused, and hand on the locks of that attempt.
// formal: core — Start again only after an attempt that wrote nothing, and not after the queue has given up. | Awaited MongoDB driver and Tokio clock | The number of attempts is fixed. Also decided by conversation_commit::rules::queue_open. | checkpoint_publication::rules::checkpoint_attempt_next
async fn repeat<C: Change>(
    change: &mut C,
    writer: &Writer<'_>,
) -> Result<(Sent<C::Written>, Option<C::Locks>), SandboxStoreError> {
    let mut last = None;
    for number in 0..TRANSACTION_ATTEMPTS {
        change.waits();
        contention_backoff(number).await;
        // Queued controls go between two attempts. Every attempt checks the same change again.
        let guards = change.resumes().await;
        if writer.queue.ended() {
            return Err(SandboxStoreError::Conflict);
        }
        let next = checkpoint_attempt_next(attempt(change, writer).await);
        if let Some(sent) = follow(next, (C::CHECKPOINT, C::CONTEXT), &mut last)? {
            return Ok((sent, guards));
        }
    }
    Err(exhausted(last))
}

/// Run one transaction and name its end.
// formal: blocked — Open a session under the permit of the member, write, ask for the present authority and send one commit. | Awaited MongoDB driver and Tokio | checkpoint_attempt_next decides what follows each end, and a refused write is aborted before its end is named. | conversation_commit::only_a_failure_without_a_write_starts_again
async fn attempt<C: Change>(change: &mut C, writer: &Writer<'_>) -> End<C::Written> {
    let queue = writer.queue;
    let opened = open_admitted(writer, queue.bound(store_deadline()));
    let (mut session, admission) = match opened.await {
        Ok(opened) => opened,
        Err(error @ AdmittedOpenError::Timeout) => {
            return End::Refused(if queue.ended() {
                error.into_conflict()
            } else {
                change.failed(Failure::Waiting);
                before_commit(C::CHECKPOINT, error.into_store())
            });
        }
        Err(AdmittedOpenError::Driver(error)) => {
            change.failed(Failure::Opening(&error));
            return driver_end(error);
        }
    };
    change.opened();
    run_admitted(admission, || async {
        if queue.ended() {
            return End::Refused(SandboxStoreError::Conflict);
        }
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) => {
                change.failed(Failure::Opening(&error));
                return driver_end(error);
            }
        };
        let written = change.write(&mut scope).await;
        scope.release();
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                let end = match error {
                    TransactionLogError::Domain(error) => {
                        change.failed(Failure::Refused(&error));
                        End::Refused(before_commit(C::CHECKPOINT, error))
                    }
                    TransactionLogError::Driver(error) => {
                        change.failed(Failure::Writing(&error));
                        driver_end(error)
                    }
                };
                let _ = session.abort_guarded().await;
                return end;
            }
        };
        if let Some(mutation) = writer.mutation {
            if let Err(error) = require_current(mutation, &mut session).await {
                return End::Refused(before_commit(C::CHECKPOINT, error));
            }
        }
        let outcome = commit_observed(&mut session, C::unanswered).await;
        change.failed(Failure::Commit(&outcome));
        End::Sent {
            outcome,
            at: session.operation_time(),
            written,
        }
    })
    .await
}

// formal: blocked — Ask the Kit whether the driver may try again. | MongoDB driver error | The verifier does not see the labels of the error. | conversation_commit::only_a_failure_without_a_write_starts_again
fn driver_end<W>(error: Error) -> End<W> {
    End::Driver {
        transient: is_transient(&error),
        error,
    }
}

/// Keep the error of an attempt that starts again, and name the answer of every other one.
// formal: blocked — Give each decided end its answer. | MongoDB driver error | Decided by checkpoint_publication::rules::checkpoint_attempt_next. The text of each error is kept. | conversation_commit::each_end_has_its_answer
fn follow<W>(
    next: Next<W>,
    (checkpoint, context): (bool, &'static str),
    last: &mut Option<String>,
) -> Result<Option<Sent<W>>, SandboxStoreError> {
    match next {
        Next::Published(written) => Ok(Some(Sent {
            written,
            unknown: None,
        })),
        Next::Read { error, at, written } => Ok(Some(Sent {
            written,
            unknown: Some((error, at)),
        })),
        Next::Again(error) => {
            *last = Some(error.to_string());
            Ok(None)
        }
        Next::Admit(never) => match never {},
        Next::Refused(error) => Err(error),
        Next::Unpublished(error) => Err(before_commit(checkpoint, unavailable(&error))),
        Next::Unavailable(error) => Err(unavailable(&error)),
        Next::Unreadable(error) => Err(SandboxStoreError::Unavailable(format!(
            "{context} remained unknown without an operation time: {error}"
        ))),
    }
}

/// Name a refusal before the commit. Only such a refusal proves that a checkpoint was not stored.
// formal: core — Rename only an unavailable store, and keep its text. | conversation_commit::rules::names_unpublished
fn before_commit(checkpoint: bool, error: SandboxStoreError) -> SandboxStoreError {
    let store_failed = matches!(error, SandboxStoreError::Unavailable(_));
    match error {
        SandboxStoreError::Unavailable(detail) if names_unpublished(checkpoint, store_failed) => {
            SandboxStoreError::AgentMessageUpdateUnpublished(detail)
        }
        other => other,
    }
}

// formal: no decision — Keep the text of a driver error.
fn unavailable(error: &Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

/// Every attempt failed before a possible commit, or the server has aborted it. A caller may read again
/// and try again. An unknown commit never ends here.
// formal: no decision — Log the last driver error and answer with a conflict.
fn exhausted(last: Option<String>) -> SandboxStoreError {
    tracing::warn!(
        reason = last.as_deref().unwrap_or("no driver result"),
        "Conversation transaction contention exhausted the bounded retry budget"
    );
    SandboxStoreError::Conflict
}

/// Wait for the read-back of a commit without an answer. It goes on when the caller goes away.
// formal: blocked — Run the read-back in a task of its own, and refuse a change that it does not find. | Awaited MongoDB driver and Tokio | The read-back compares the stored rows. Every other end is unavailable with the text of the commit. | conversation_commit::an_unknown_commit_is_read_back_and_never_written_again
async fn read_back<T: Send + 'static>(
    context: &'static str,
    error: Error,
    found: impl Future<Output = Result<Option<T>, SandboxStoreError>> + Send + 'static,
) -> Result<T, SandboxStoreError> {
    wait_for_reconciliation(context, inherit_commands(found))
        .await
        .map_err(|deadline| {
            SandboxStoreError::Unavailable(format!("{deadline}; ambiguous commit: {error}"))
        })??
        .ok_or_else(|| {
            SandboxStoreError::Unavailable(format!("{context} remained unknown: {error}"))
        })
}

/// Prove that the writer of a stored answer may still give it. Nothing of the proof is committed.
// formal: core — Ask again only after a failure that wrote nothing. | Awaited MongoDB driver and Tokio clock | require_checkpoint_writer compares the Agent and the checkpoint. Also decided by checkpoint_publication::rules::checkpoint_attempt_next. | conversation_commit::rules::answer_needs_proof
pub async fn prove_writer<A: ConversationCommitPort>(
    application: &A,
    agent: &AgentId,
    authority: Option<ReplayAuthority<'_>>,
    owner: Option<&OwnershipToken>,
    next: &AgentMessageCheckpoint,
) -> Result<(), SandboxStoreError> {
    let ownership = application.writer_ownership();
    if !answer_needs_proof(authority.is_some(), ownership.owned) {
        return Ok(());
    }
    let store = application.checkpoint_work().publication.store;
    let (gate, operation) = (application.member_admission(), "agent_checkpoint_replay");
    let member = writing_member(application, agent, owner);
    let mut last = None;
    for number in 0..TRANSACTION_ATTEMPTS {
        contention_backoff(number).await;
        let (member, deadline) = (member.as_deref(), store_deadline());
        let opened =
            admit_session::<GuardedSession>(store.client, gate, member, deadline, operation);
        let proved = match opened.await {
            Ok((mut session, admission)) => {
                let writer = (agent, owner);
                let proof = require_checkpoint_writer(
                    store,
                    &ownership,
                    writer,
                    authority,
                    next,
                    &mut session,
                );
                with_member_permit(admission, proof).await
            }
            Err(error @ AdmittedOpenError::Timeout) => return Err(error.into_store()),
            Err(AdmittedOpenError::Driver(error)) => Err(TransactionLogError::Driver(error)),
        };
        let end: End<()> = match proved {
            Ok(()) => return Ok(()),
            Err(TransactionLogError::Domain(error)) => End::Refused(error),
            Err(TransactionLogError::Driver(error)) => driver_end(error),
        };
        follow(
            checkpoint_attempt_next(end),
            (false, "agent message replay"),
            &mut last,
        )?;
    }
    Err(exhausted(last))
}
