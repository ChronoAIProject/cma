//! Run each write of a startup in its own transaction, and read back a commit that stays unknown.
//!
//! Every session runs on an isolated client. One owner cleans it up when a deadline ends it.
use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};
use cma_operation_runner::fenced_timeout::Confirmed;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{error::Error, Client};
use std::{future::Future, sync::Arc};
use tokio::time::{timeout_at, Instant};

use super::{
    claim::StartupStore,
    projection::classification::{unavailable, ApplyError},
};
use crate::{
    agent_log_segments::{
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::PublicationStore,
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
use rules::{commit_end, read_commit, read_end, write_end, ReadEnd, Seen, Settled, WriteEnd};

/// The sessions that the application gives to a startup.
pub trait StartupSessions:
    StartupStore + PublicationStore<Identity = TransactionIdentity> + Sized
{
    /// The owner of every session that a deadline ends.
    fn session_cleanup(&self) -> &Arc<QuarantineCapacity>;

    /// This store on another client of the same database.
    fn on_client(&self, client: &Client) -> Self;

    /// Open a session with the write permit of this member.
    fn admitted_session<'a>(
        &'a self,
        member: &'a str,
        deadline: Instant,
        operation: &'static str,
    ) -> impl Future<Output = Result<(GuardedSession, Option<AdmittedTransaction>), SandboxStoreError>>
           + Send
           + 'a;

    /// Run the work under the publication scope that is active, if there is one.
    fn in_publication_scope<T>(&self, work: impl Future<Output = T>) -> impl Future<Output = T>;
}

/// One step of a startup inside its own transaction.
pub(super) trait StartupStep<S> {
    type Output;

    async fn run(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
    ) -> Result<Self::Output, ApplyError>;
}

/// A write step with the member that writes, its deadline and its name in the admission.
pub(super) struct Writer<'a> {
    pub member: &'a str,
    pub deadline: Instant,
    pub operation: &'static str,
}

/// A session with the store on its client and the scope that its owner runs in.
type OpenedSession<S> = (QuarantinedSession, S, QuarantineScope);

impl Writer<'_> {
    // formal: blocked — Repeat an attempt that kept nothing, within the deadline. | tokio clock and MongoDB driver | rules::write_end and rules::commit_end alone let another attempt start. | agent_startup_attempt::a_write_is_repeated_until_its_attempts_or_its_deadline_end
    pub(super) async fn settle<S, P, T>(
        &self,
        store: &S,
        step: &P,
        current: impl Fn() -> bool,
    ) -> Result<Settled<T, Error>, SandboxStoreError>
    where
        S: StartupSessions,
        P: StartupStep<S, Output = Confirmed<T>>,
    {
        for attempt in 0..TRANSACTION_ATTEMPTS {
            await_attempt(self.deadline, attempt).await?;
            if let Some(settled) = self.attempt(store, step, &current).await? {
                return Ok(settled);
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Write once and commit only what applied for a current operation. | tokio clock and MongoDB driver | The commit names its own rule, commit_end. A deadline that ends the attempt before its commit is a conflict. | agent_log_segments::startup_failure::attempt::rules::write_end
    async fn attempt<S, P, T>(
        &self,
        store: &S,
        step: &P,
        current: impl Fn() -> bool,
    ) -> Result<Option<Settled<T, Error>>, SandboxStoreError>
    where
        S: StartupSessions,
        P: StartupStep<S, Output = Confirmed<T>>,
    {
        let deadline = self.deadline;
        let (mut session, isolated, quarantine) = self.open(store).await?;
        let settled = isolated
            .in_publication_scope(quarantine.run(async {
                if Instant::now() >= deadline {
                    return Err(SandboxStoreError::Conflict);
                }
                let Some(written) = run_step(&mut session, &isolated, deadline, step).await? else {
                    return Err(SandboxStoreError::Conflict);
                };
                let written = match write_end(written, transient, current) {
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
            }))
            .await;
        // The session ends before its client does.
        drop(isolated);
        drop(session);
        settled
    }

    /// The cleanup slot is taken first. Saturated cleanup fails at once and holds no permit.
    // formal: blocked — Take a cleanup slot and an isolated client before the admission. | tokio clock and MongoDB driver | An admission that the deadline ends is a conflict. | agent_startup_attempt::a_busy_cleanup_or_a_late_session_ends_a_write
    async fn open<S: StartupSessions>(
        &self,
        store: &S,
    ) -> Result<OpenedSession<S>, SandboxStoreError> {
        let Self {
            member,
            deadline,
            operation,
        } = *self;
        let slot = store
            .session_cleanup()
            .try_reserve()
            .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
        let epoch = store
            .session_cleanup()
            .checkout_client()
            .map_err(unavailable)?;
        let isolated = store.on_client(epoch.client());
        let admitted = isolated.admitted_session(member, deadline, operation);
        let (session, admission) = timeout_at(deadline, admitted)
            .await
            .map_err(|_| SandboxStoreError::Conflict)??;
        let (session, quarantine) =
            QuarantinedSession::with_admission(session.disarm(), epoch, slot, admission);
        Ok((session, isolated, quarantine))
    }
}

// formal: blocked — Wait for the turn of an attempt. | tokio clock and Mongo kit backoff | A deadline that ends the wait is a conflict. | agent_startup_attempt::a_write_is_repeated_until_its_attempts_or_its_deadline_end
pub(super) async fn await_attempt(
    deadline: Instant,
    attempt: usize,
) -> Result<(), SandboxStoreError> {
    let waited = timeout_at(deadline, contention_backoff(attempt)).await;
    if waited.is_err() || Instant::now() >= deadline {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

// formal: core — Read a write back in its own transaction and commit that read. | tokio clock and MongoDB driver | The commit names its own rule, read_commit. A deadline that ends the read before its commit leaves it expired. | agent_log_segments::startup_failure::attempt::rules::read_end
pub(super) async fn read_back<S, P, T>(
    store: &S,
    deadline: Instant,
    step: &P,
) -> Result<Seen<T, Error>, SandboxStoreError>
where
    S: StartupSessions,
    P: StartupStep<S, Output = Option<Confirmed<T>>>,
{
    if Instant::now() >= deadline {
        return Ok(Seen::Expired);
    }
    let Some((mut session, isolated, quarantine)) = open_unadmitted(store, deadline).await? else {
        return Ok(Seen::Expired);
    };
    let seen = isolated
        .in_publication_scope(quarantine.run(async {
            let Some(read) = run_step(&mut session, &isolated, deadline, step).await? else {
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
        }))
        .await;
    // The session ends before its client does.
    drop(isolated);
    drop(session);
    seen
}

// formal: blocked — Take a cleanup slot and open a session on an isolated client. | tokio clock and MongoDB driver | A read holds no write permit. The deadline leaves no session. | agent_startup_attempt::a_busy_cleanup_ends_a_read
async fn open_unadmitted<S: StartupSessions>(
    store: &S,
    deadline: Instant,
) -> Result<Option<OpenedSession<S>>, SandboxStoreError> {
    let slot = store
        .session_cleanup()
        .try_reserve()
        .map_err(|_| SandboxStoreError::TransactionCleanupCapacityExhausted)?;
    let epoch = store
        .session_cleanup()
        .checkout_client()
        .map_err(unavailable)?;
    let Ok(session) = timeout_at(deadline, epoch.client().start_session()).await else {
        return Ok(None);
    };
    let session = session.map_err(unavailable)?;
    let isolated = store.on_client(epoch.client());
    let (session, quarantine) = QuarantinedSession::new(session, epoch, slot);
    Ok(Some((session, isolated, quarantine)))
}

/// Open the transaction and run one step in it. No result means that the deadline ended the
/// session, which its owner cleans up.
// formal: blocked — Hand a session to its cleanup when the deadline ends the opener or the step. | tokio clock and MongoDB driver | A refused opener leaves nothing to clean up. | agent_startup_attempt::a_deadline_hands_the_session_to_its_cleanup
async fn run_step<S, P: StartupStep<S>>(
    session: &mut QuarantinedSession,
    store: &S,
    deadline: Instant,
    step: &P,
) -> Result<Option<Result<P::Output, ApplyError>>, SandboxStoreError> {
    session.arm();
    let mut scope = match timeout_at(deadline, TransactionScope::start(session.as_mut())).await {
        Ok(Ok(scope)) => scope,
        Ok(Err(error)) => {
            session.disarm();
            return Err(unavailable(error));
        }
        Err(_) => {
            session.quarantine();
            return Ok(None);
        }
    };
    let result = timeout_at(deadline, step.run(store, &mut scope)).await;
    let _ = scope.release();
    match result {
        Ok(result) => Ok(Some(result)),
        Err(_) => {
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
