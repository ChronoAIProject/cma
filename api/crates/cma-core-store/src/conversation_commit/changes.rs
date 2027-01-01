//! The two changes that a commit writes, and how their failures are counted.

use cma_kit_mongo::transactions::{driver_code, is_transient, CommitResolution};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        agent_io::InterruptBindReject,
        store::{AgentConversationMutation, SandboxStoreError},
        AgentUpdateOutcome,
    },
};
use layer3_adapter::terminal_observation::Outcome;
use mongodb::error::Error;

use super::{
    diagnostics::report_aborted_write,
    lock_locally,
    rules::{counted_retry, fenced_after, CountedRetry, FailedAt},
    Applied, CheckpointCommit, ConversationCommitPort, Held,
};
use crate::{
    agent_log_segments::{
        conversation::{
            self, adoption::Prepared, checkpoint, fence_checkpoint_writer, ConversationReceipt,
            PublicationSource,
        },
        transaction_scope::TransactionScope,
    },
    agent_output_telemetry::terminal::commit_retry,
    conversation_interrupt_timing::{rules::write_conflict, Stage, Timing},
};

/// The locks of this process for one attempt: of the Agent, then of the platform.
pub(super) type LocalGuards<'s> = (Held<'s>, Option<Held<'s>>);

/// Where an attempt failed. It is only counted. checkpoint_attempt_next decides what follows.
pub(super) enum Failure<'e> {
    /// No permit came in time.
    Waiting,
    Opening(&'e Error),
    Refused(&'e SandboxStoreError),
    Writing(&'e Error),
    /// The commit was sent. It may also have succeeded.
    Commit(&'e CommitResolution<Error>),
}

/// One change that an attempt writes in its transaction.
pub(super) trait Change: Send {
    type Written: Send;
    /// The locks that are held for one attempt.
    type Locks: Send;
    /// Whether a refusal before the commit says that the update was not stored.
    const CHECKPOINT: bool;
    /// The name of its commit in an error.
    const CONTEXT: &'static str;

    /// The next attempt waits first.
    fn waits(&mut self);
    /// The next attempt begins. Its locks are held until it has ended.
    fn resumes(&mut self) -> BoxFuture<'_, Option<Self::Locks>>;
    /// The session is open.
    fn opened(&mut self);
    fn write<'x>(
        &'x mut self,
        scope: &'x mut TransactionScope<'_>,
    ) -> BoxFuture<'x, Applied<Self::Written>>;
    fn failed(&mut self, at: Failure<'_>);
    /// The commit was sent and has no answer yet.
    fn unanswered();
}

/// A conversation write. Its locks are held by its caller for all attempts.
pub(super) struct ConversationChange<'a, 't, A> {
    pub application: &'a A,
    pub mutation: &'a AgentConversationMutation,
    pub adoption: Option<&'a Prepared>,
    pub timing: &'a mut Timing<'t>,
}

impl<'a, A: ConversationCommitPort> Change for ConversationChange<'a, '_, A> {
    type Written = ConversationReceipt;
    type Locks = LocalGuards<'a>;
    const CHECKPOINT: bool = false;
    const CONTEXT: &'static str = "agent conversation commit";

    // formal: no decision — Time the wait before an attempt.
    fn waits(&mut self) {
        self.timing.enter(Stage::Backoff);
    }

    // formal: no decision — Time the wait for a permit.
    fn resumes(&mut self) -> BoxFuture<'_, Option<LocalGuards<'a>>> {
        self.timing.enter(Stage::MemberAdmission);
        Box::pin(std::future::ready(None))
    }

    // formal: no decision — Time the transaction.
    fn opened(&mut self) {
        self.timing.enter(Stage::Transaction);
    }

    // formal: no decision — Publish the change as a conversation.
    fn write<'x>(
        &'x mut self,
        scope: &'x mut TransactionScope<'_>,
    ) -> BoxFuture<'x, Applied<ConversationReceipt>> {
        let source = PublicationSource::Conversation;
        let (mutation, adoption) = (self.mutation, self.adoption);
        Box::pin(async move {
            let work = self.application.checkpoint_work().publication;
            conversation::apply(source, &work, mutation, None, None, adoption, scope).await
        })
    }

    // formal: blocked — Count a driver error for the timed command, and record the first refusal of an interrupt. | MongoDB driver error and process counters | Nothing is answered here. The code of a write conflict is decided by conversation_interrupt_timing::rules::write_conflict. | conversation_commit::a_failed_attempt_is_counted_where_it_failed
    fn failed(&mut self, at: Failure<'_>) {
        match at {
            Failure::Waiting => InterruptBindReject::MemberAdmission.record(),
            Failure::Refused(_) => InterruptBindReject::Publication.record(),
            Failure::Opening(error) => self.timing.driver_error(error),
            Failure::Writing(error) => {
                self.timing.driver_error(error);
                if is_transient(error) && write_conflict(driver_code(error)) {
                    report_aborted_write(self.mutation);
                }
            }
            Failure::Commit(CommitResolution::Unknown(error)) => {
                self.timing.driver_error(error);
                self.timing.enter(Stage::Reconciliation);
            }
            Failure::Commit(CommitResolution::Retry(error) | CommitResolution::Failed(error)) => {
                self.timing.driver_error(error);
            }
            Failure::Commit(CommitResolution::Committed) => {}
        }
    }

    // formal: no decision — A conversation write counts no commit without an answer.
    fn unanswered() {}
}

/// A checkpoint with the change that it describes. Every attempt takes the locks again.
pub(super) struct CheckpointChange<'s, 'a, A> {
    pub application: &'s A,
    pub commit: &'a CheckpointCommit,
    pub adoption: Option<&'a Prepared>,
    pub owner: Option<&'a OwnershipToken>,
    /// The locks of the first attempt. They were taken before the adoption was prepared.
    pub held: Option<LocalGuards<'s>>,
}

impl<'s, A: ConversationCommitPort> Change for CheckpointChange<'s, '_, A> {
    type Written = (AgentUpdateOutcome, Option<ConversationReceipt>);
    type Locks = LocalGuards<'s>;
    const CHECKPOINT: bool = true;
    const CONTEXT: &'static str = "agent message commit";

    // formal: no decision — A checkpoint is not timed by stage.
    fn waits(&mut self) {}

    // formal: no decision — Use the locks of the preparation once, then take them for each attempt.
    fn resumes(&mut self) -> BoxFuture<'_, Option<LocalGuards<'s>>> {
        if let Some(held) = self.held.take() {
            return Box::pin(std::future::ready(Some(held)));
        }
        let (agent, mutation) = (&self.commit.current.id, self.commit.mutation.as_ref());
        let locks = lock_locally(self.application, agent, mutation);
        Box::pin(async move { Some(locks.await) })
    }

    // formal: no decision — A checkpoint is not timed by stage.
    fn opened(&mut self) {}

    /// Fence the writer in the same transaction when the step itself has not done it.
    // formal: core — Store the checkpoint, then fence the writer of a replay or of a quiet checkpoint. | MongoDB transaction | The publication writes its own fence before its preconditions. | conversation_commit::rules::fenced_after
    fn write<'x>(
        &'x mut self,
        scope: &'x mut TransactionScope<'_>,
    ) -> BoxFuture<'x, Applied<Self::Written>> {
        Box::pin(async move {
            let (work, commit) = (self.application.checkpoint_work(), self.commit);
            let (current, store) = (&commit.current, work.publication.store);
            let (previous, mutation) = (commit.previous.as_ref(), commit.mutation.as_ref());
            let (outcome, publication) = Box::pin(checkpoint::apply(
                &work,
                (current, self.adoption),
                previous,
                &commit.next,
                mutation,
                &commit.authority,
                scope,
            ))
            .await?;
            if fenced_after(publication.is_some()) {
                let ownership = self.application.writer_ownership();
                fence_checkpoint_writer(store, &ownership, &current.id, self.owner, scope).await?;
            }
            Ok((outcome, publication))
        })
    }

    // formal: core — Name the place of the failure, and count it in the record of the commit. | MongoDB driver error and process counters | Nothing is answered here. | conversation_commit::rules::counted_retry
    fn failed(&mut self, at: Failure<'_>) {
        let counted = match at {
            Failure::Waiting => counted_retry(FailedAt::Opening, false),
            Failure::Opening(error) => counted_retry(FailedAt::Opening, is_transient(error)),
            Failure::Writing(error) => counted_retry(FailedAt::Writing, is_transient(error)),
            Failure::Refused(error) => {
                let conflict = matches!(error, SandboxStoreError::Conflict);
                counted_retry(FailedAt::Refused, conflict)
            }
            Failure::Commit(outcome) => {
                let again = matches!(outcome, CommitResolution::Retry(_));
                counted_retry(FailedAt::Commit, again)
            }
        };
        match counted {
            Some(CountedRetry::Unavailable) => commit_retry(Outcome::Unavailable),
            Some(CountedRetry::Conflict) => commit_retry(Outcome::Conflict),
            None => {}
        }
    }

    // formal: no decision — Count a commit without an answer.
    fn unanswered() {
        commit_retry(Outcome::UnknownCommit);
    }
}
