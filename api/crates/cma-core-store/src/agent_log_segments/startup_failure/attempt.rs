//! Run each write of a startup in its own transaction, and read back a commit that stays unknown.
//!
//! Every session runs on an isolated client. One owner cleans it up when a deadline ends it.
use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};
use cma_operation_runner::fenced_timeout::Confirmed;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{error::Error, Client};
use std::{convert::Infallible, sync::Arc};
use tokio::time::{timeout_at, Instant};

use super::projection::classification::{unavailable, ApplyError};
use crate::{
    agent_log_segments::{
        log_store::{AgentLogs, LendLogs},
        read_observation::ReadPort,
        transaction_scope::TransactionScope,
    },
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        publication::{commit_transaction, CommitOutcome},
        AdmittedTransaction, GuardedSession, GuardedTerminal, QuarantineCapacity, QuarantineScope,
        QuarantinedSession,
    },
};

#[doc(hidden)]
pub mod rules;
use rules::{
    attempt_starts, commit_end, read_commit, read_end, step_stage, write_end, ReadEnd, Seen,
    Settled, StepStage, WriteEnd,
};

/// Open a session with the write permit of this member, before the deadline, for a named operation.
pub type OpenSession<A> = for<'a> fn(
    &'a A,
    &'a str,
    Instant,
    &'static str,
) -> BoxFuture<
    'a,
    Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError>,
>;

/// Run the work under the publication scope that is active, if there is one.
pub type InPublicationScope<A, T> = for<'a> fn(&'a A, BoxFuture<'a, T>) -> BoxFuture<'a, T>;

/// The answer of one write attempt. Nothing means that another attempt may start.
pub type Attempted<T> = Result<Option<Settled<T, Error>>, SandboxStoreError>;

/// The answer of one read-back.
pub type ReadBack<T> = Result<Seen<T, Error>, SandboxStoreError>;

/// The application's part in a session that reads a write back.
pub struct ReadSessions<A, P, R> {
    /// The owner of every session that a deadline ends.
    pub cleanup: fn(&A) -> &Arc<QuarantineCapacity>,
    /// The same store on another client of its database.
    pub on_client: fn(&A, &Client) -> A,
    /// The log of the store that `on_client` returns.
    pub logs: LendLogs<A, P>,
    pub publication_scope: InPublicationScope<A, ReadBack<R>>,
}

/// The application's part in the sessions of a write and of its read-back.
pub struct WriteSessions<A, P, W, R> {
    pub open_session: OpenSession<A>,
    pub publication_scope: InPublicationScope<A, Attempted<W>>,
    pub read_back: ReadSessions<A, P, R>,
}

/// One step of a startup inside its own transaction.
pub(super) trait StartupStep<A, P>: Sync {
    type Output;

    fn run<'a>(
        &'a self,
        store: AgentLogs<'a, A, P>,
        scope: &'a mut TransactionScope<'_>,
    ) -> StepAnswer<'a, Self::Output>;
}

pub(super) type StepAnswer<'a, T> = BoxFuture<'a, Result<T, ApplyError>>;

/// A write step with the member that writes, its deadline and its name in the admission.
pub(super) struct Writer<'a> {
    pub member: &'a str,
    pub deadline: Instant,
    pub operation: &'static str,
}

/// A session with the store on its client and the scope that its owner runs in.
type OpenedSession<A> = (QuarantinedSession, A, QuarantineScope);

impl Writer<'_> {
    // formal: blocked — Repeat an attempt that kept nothing, within the deadline. | tokio clock and MongoDB driver | rules::write_end and rules::commit_end alone let another attempt start. | agent_startup_attempt::a_write_is_repeated_until_its_attempts_or_its_deadline_end
    pub(super) async fn settle<A: Sync, P: ReadPort, T, W, R>(
        &self,
        store: &A,
        sessions: &WriteSessions<A, P, W, R>,
        step: &T,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Result<Settled<W, Error>, SandboxStoreError>
    where
        T: StartupStep<A, P, Output = Confirmed<W>>,
        W: Send,
    {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            await_attempt(self.deadline, attempt).await?;
            if let Some(settled) = self.attempt(store, sessions, step, current).await? {
                return Ok(settled);
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Write once and commit only what applied for a current operation. | tokio clock and MongoDB driver | The commit names its own rule, commit_end. A deadline that ends the attempt before its commit is a conflict. | agent_log_segments::startup_failure::attempt::rules::write_end
    async fn attempt<A: Sync, P: ReadPort, T, W, R>(
        &self,
        store: &A,
        sessions: &WriteSessions<A, P, W, R>,
        step: &T,
        current: &(dyn Fn() -> bool + Sync),
    ) -> Attempted<W>
    where
        T: StartupStep<A, P, Output = Confirmed<W>>,
        W: Send,
    {
        let deadline = self.deadline;
        let (mut session, isolated, quarantine) = self.open(store, sessions).await?;
        let logs = (sessions.read_back.logs)(&isolated);
        let work = quarantine.run(async {
            if Instant::now() >= deadline {
                return Err(SandboxStoreError::Conflict);
            }
            let Some(written) = run_step(&mut session, logs, deadline, step).await? else {
                return Err(SandboxStoreError::Conflict);
            };
            let written = match write_end(written, transient).settle(current) {
                WriteEnd::Commit(written) => written,
                WriteEnd::Abort(settled) => {
                    if !abort(&mut session, deadline).await? {
                        return Err(SandboxStoreError::Conflict);
                    }
                    return settled.map_err(ApplyError::into_store);
                }
            };
            if Instant::now() >= deadline {
                session.quarantine();
                return Err(SandboxStoreError::Conflict);
            }
            let committed = commit(&mut session, deadline).await;
            commit_end(written, committed).map_err(unavailable)
        });
        let settled = (sessions.publication_scope)(&isolated, Box::pin(work)).await;
        // The session ends before its client does.
        drop(isolated);
        drop(session);
        settled
    }

    /// The cleanup slot is taken first. Saturated cleanup fails at once and holds no permit.
    // formal: blocked — Take a cleanup slot and an isolated client before the admission. | tokio clock and MongoDB driver | An admission that the deadline ends is a conflict. | agent_startup_attempt::a_busy_cleanup_or_a_late_session_ends_a_write
    async fn open<A, P, W, R>(
        &self,
        store: &A,
        sessions: &WriteSessions<A, P, W, R>,
    ) -> Result<OpenedSession<A>, SandboxStoreError> {
        let Self {
            member,
            deadline,
            operation,
        } = *self;
        let ReadSessions {
            cleanup, on_client, ..
        } = sessions.read_back;
        let slot = cleanup(store)
            .try_reserve()
            .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
        let epoch = cleanup(store).checkout_client().map_err(unavailable)?;
        let isolated = on_client(store, epoch.client());
        let admitted = (sessions.open_session)(&isolated, member, deadline, operation);
        let (session, admission) = timeout_at(deadline, admitted)
            .await
            .map_err(|_| SandboxStoreError::Conflict)??;
        let (session, quarantine) =
            QuarantinedSession::with_admission(session.disarm(), epoch, slot, admission);
        Ok((session, isolated, quarantine))
    }
}

// formal: core — Wait for the turn of an attempt. | tokio clock and Mongo kit backoff | The clock is read only after a wait that ended. A refused turn is a conflict. | agent_log_segments::startup_failure::attempt::rules::attempt_starts
pub(super) async fn await_attempt(
    deadline: Instant,
    attempt: usize,
) -> Result<(), SandboxStoreError> {
    let waited = timeout_at(deadline, contention_backoff(attempt)).await;
    let left = |_| {
        deadline
            .saturating_duration_since(Instant::now())
            .as_nanos()
    };
    if !attempt_starts(waited.ok().map(left)) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: core — Read a write back in its own transaction and commit that read. | tokio clock and MongoDB driver | The commit names its own rule, read_commit. A deadline that ends the read before its commit leaves it expired. | agent_log_segments::startup_failure::attempt::rules::read_end
pub(super) async fn read_back<A: Sync, P: ReadPort, T, R>(
    store: &A,
    sessions: &ReadSessions<A, P, R>,
    deadline: Instant,
    step: &T,
) -> ReadBack<R>
where
    T: StartupStep<A, P, Output = Option<Confirmed<R>>>,
    R: Send,
{
    if Instant::now() >= deadline {
        return Ok(Seen::Expired);
    }
    let opened = open_unadmitted(store, sessions, deadline).await?;
    let Some((mut session, isolated, quarantine)) = opened else {
        return Ok(Seen::Expired);
    };
    let logs = (sessions.logs)(&isolated);
    let work = quarantine.run(async {
        let Some(read) = run_step(&mut session, logs, deadline, step).await? else {
            return Ok(Seen::Expired);
        };
        let stored = match read_end(read) {
            ReadEnd::Commit(stored) => stored,
            ReadEnd::Abort(seen) => {
                if !abort(&mut session, deadline).await? {
                    return Ok(Seen::Expired);
                }
                return seen.map_err(ApplyError::into_store);
            }
        };
        Ok(read_commit(stored, commit(&mut session, deadline).await))
    });
    let seen = (sessions.publication_scope)(&isolated, Box::pin(work)).await;
    // The session ends before its client does.
    drop(isolated);
    drop(session);
    seen
}

// formal: blocked — Take a cleanup slot and open a session on an isolated client. | tokio clock and MongoDB driver | A read holds no write permit. The deadline leaves no session. | agent_startup_attempt::a_busy_cleanup_ends_a_read
async fn open_unadmitted<A, P, R>(
    store: &A,
    sessions: &ReadSessions<A, P, R>,
    deadline: Instant,
) -> Result<Option<OpenedSession<A>>, SandboxStoreError> {
    let cleanup = sessions.cleanup;
    let slot = cleanup(store)
        .try_reserve()
        .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
    let epoch = cleanup(store).checkout_client().map_err(unavailable)?;
    let Ok(session) = timeout_at(deadline, epoch.client().start_session()).await else {
        return Ok(None);
    };
    let session = session.map_err(unavailable)?;
    let isolated = (sessions.on_client)(store, epoch.client());
    let (session, quarantine) = QuarantinedSession::new(session, epoch, slot);
    Ok(Some((session, isolated, quarantine)))
}

/// Open the transaction and run one step in it. No result means that the deadline ended the
/// session, which its owner cleans up.
// formal: core — Hand a session to its cleanup when the deadline ends the opener or the step. | tokio clock and MongoDB driver | The step has no driver error of its own: its whole result, with its error, goes to the settlement. | agent_log_segments::startup_failure::attempt::rules::step_stage
async fn run_step<A: Sync, P: ReadPort, T: StartupStep<A, P>>(
    session: &mut QuarantinedSession,
    store: AgentLogs<'_, A, P>,
    deadline: Instant,
    step: &T,
) -> Result<Option<Result<T::Output, ApplyError>>, SandboxStoreError> {
    session.arm();
    let opened = timeout_at(deadline, TransactionScope::start(session.as_mut())).await;
    let mut scope = match step_stage(opened.ok()) {
        StepStage::Ended(scope) => scope,
        StepStage::Disarm(error) => {
            session.disarm();
            return Err(unavailable(error));
        }
        StepStage::Quarantine => {
            session.quarantine();
            return Ok(None);
        }
    };
    let result = timeout_at(deadline, step.run(store, &mut scope)).await;
    let _ = scope.release();
    match step_stage(result.ok().map(Ok::<_, Infallible>)) {
        StepStage::Ended(result) => Ok(Some(result)),
        StepStage::Disarm(never) => match never {},
        StepStage::Quarantine => {
            session.quarantine();
            Ok(None)
        }
    }
}

// formal: blocked — Abort within the deadline and keep the cleanup only for an abort without an answer. | tokio clock and MongoDB driver | False means that the deadline ended the abort. | agent_startup_attempt::a_deadline_hands_the_session_to_its_cleanup
async fn abort(
    session: &mut QuarantinedSession,
    deadline: Instant,
) -> Result<bool, SandboxStoreError> {
    match timeout_at(deadline, session.as_mut().abort_guarded()).await {
        Ok(aborted) => {
            session.disarm();
            aborted.map(|()| true).map_err(unavailable)
        }
        Err(_) => {
            session.quarantine();
            Ok(false)
        }
    }
}

// formal: blocked — Commit within the deadline and keep the cleanup only for a commit without an answer. | tokio clock and MongoDB driver | The outcome of the driver is passed on unchanged. | agent_startup_attempt::a_deadline_hands_the_session_to_its_cleanup
async fn commit(session: &mut QuarantinedSession, deadline: Instant) -> Option<CommitOutcome> {
    match timeout_at(deadline, commit_transaction(session.as_mut())).await {
        Ok(outcome) => {
            session.disarm();
            Some(outcome)
        }
        Err(_) => {
            session.quarantine();
            None
        }
    }
}

// formal: blocked — Ask the driver whether its own error is transient. | MongoDB driver | Decided by cma_kit_mongo::transactions::is_transient. An error of the store never is. | agent_startup_attempt::only_a_transient_driver_error_starts_again
pub(super) fn transient(error: &ApplyError) -> bool {
    matches!(error, ApplyError::Driver(error) if is_transient(error))
}
