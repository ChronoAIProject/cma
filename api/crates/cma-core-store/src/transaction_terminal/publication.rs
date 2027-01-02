//! Agent Manager transaction isolation, publication fencing and terminal commands.
use std::future::Future;
use std::sync::Arc;

use cma_kit_mongo::transactions::{
    acknowledged_abort_reply, commit_with, driver_code, is_confirmed_abort_error,
    is_transaction_write_conflict, server_selection_failed, CommitFailure, CommitOperation,
    CommitResolution,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::{SandboxStoreError, WorkAuthority};
use mongodb::{error::Error, ClientSession};

use super::command_timing::CommandTiming;
use super::guarded::{GuardedTerminal as _, TerminalSession};
use super::publication_rules::{
    abort_confirmed, abort_route, barrier_cleanup, commit_admission, commit_notifies_observer,
    fence_cleanup, first_read, precommit_refusal, AbortRoute, BarrierCleanup, CommitAdmission,
    FenceCleanup, FirstRead,
};

pub type CommitOutcome = CommitResolution<Error>;

/// The claimed work that every transaction of the current task must still hold.
pub trait PublicationFence: Send + Sync {
    /// Compare and advance the claimed rows on the caller's transaction.
    fn fence<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, Result<(), Error>>;
}

tokio::task_local! { static FENCE: Arc<dyn PublicationFence>; }

// formal: no decision — Run the work with its publication fence in task scope.
pub async fn publication_scope<T>(
    fence: Arc<dyn PublicationFence>,
    work: impl Future<Output = T>,
) -> T {
    FENCE.scope(fence, work).await
}

// formal: blocked — Forward the caller's session to the current fence once if scoped and retain its error. | tokio::task_local and MongoDB driver | The scope and session are runtime values. | transaction_publication::a_scoped_start_runs_the_original_fence_once
async fn fence_current(session: &mut ClientSession) -> Result<bool, Error> {
    if let Ok(fence) = FENCE.try_with(Arc::clone) {
        fence.fence(session).await?;
        return Ok(true);
    }
    Ok(false)
}

// formal: no decision — Trace one transaction phase around its operation.
pub async fn transaction_phase<T>(
    worker: &'static str,
    phase: &'static str,
    operation: impl Future<Output = T>,
) -> T {
    let started = tokio::time::Instant::now();
    tracing::debug!(target: "cma_worker_transactions", worker, phase, "transaction phase entered");
    let result = operation.await;
    tracing::debug!(target: "cma_worker_transactions", worker, phase,
        elapsed_ms = started.elapsed().as_millis(), "transaction phase completed");
    result
}

struct GuardedCommit<'a, F> {
    session: &'a mut ClientSession,
    unknown: F,
}

impl<F: FnMut() + Send> CommitOperation for GuardedCommit<'_, F> {
    type Error = Error;

    // formal: core — Notify the observer once exactly when the guarded commit result is unknown. | MongoDB driver and observer | The guard supplies the actual result and the observer runs once on the proved selection. | transaction_terminal::publication_rules::commit_notifies_observer
    async fn commit(&mut self) -> Result<(), CommitFailure<Error>> {
        let result = self
            .session
            .commit_guarded()
            .await
            .map_err(CommitFailure::from);
        if commit_notifies_observer(&result) {
            (self.unknown)();
        }
        result
    }
}

// formal: no decision — Start with best-effort fence cleanup and return the original error.
pub async fn start_transaction(session: &mut ClientSession) -> Result<(), Error> {
    start_transaction_with_phase(session, WorkFenceAbort::BestEffort)
        .await
        .map_err(|failure| failure.error)
}

/// Start a snapshot transaction whose very first command is read-only.
/// Skips the extra `aggregate: 1` barrier RTT when no scoped work-publication
/// write precedes caller reads. Callers must arm `GuardedSession` across the first
/// command until the transaction aborts or commits.
// formal: core — Skip the barrier read only outside a publication scope. | tokio task local and MongoDB driver | The caller's task owns the publication scope. | transaction_terminal::publication_rules::first_read
pub async fn start_read_first_transaction(session: &mut ClientSession) -> Result<(), Error> {
    match first_read(FENCE.try_with(|_| ()).is_ok()) {
        FirstRead::Barrier => start_transaction(session).await,
        FirstRead::Caller => cma_kit_mongo::session::start_snapshot_transaction(session).await,
    }
}

pub struct TransactionStartError {
    pub phase: &'static str,
    pub error: Error,
    pub confirmed_fence_abort: bool,
}

#[derive(Clone, Copy)]
pub enum WorkFenceAbort {
    BestEffort,
    ConfirmWriteConflict,
}

// formal: core — Read the snapshot before the fence write, and clean up by what the failed command could have changed. | MongoDB driver | The barrier is the transaction's first command. fence_cleanup judges a failed fence write. | transaction_terminal::publication_rules::barrier_cleanup
pub async fn start_transaction_with_phase(
    session: &mut ClientSession,
    work_fence_abort: WorkFenceAbort,
) -> Result<(), TransactionStartError> {
    start_transaction_with_activity(session, work_fence_abort)
        .await
        .map(|_| ())
}

/// Report separately whether the snapshot barrier sent a command and whether a
/// scoped fence ran. A successful fence may have sent a command.
// formal: core — Run the original snapshot and fence workflow, retaining each observation. | transaction_terminal::publication_rules::barrier_cleanup
pub async fn start_transaction_with_activity(
    session: &mut ClientSession,
    work_fence_abort: WorkFenceAbort,
) -> Result<(bool, bool), TransactionStartError> {
    cma_kit_mongo::session::start_snapshot_transaction(session)
        .await
        .map_err(|error| TransactionStartError {
            phase: "transaction_start",
            error,
            confirmed_fence_abort: false,
        })?;
    // Read before the work-publication fence's Sandbox or Workspace write.
    let mut timing = CommandTiming::start("transaction_snapshot", Some(session.id()));
    let barrier = transaction_phase(
        "transaction_barrier",
        "read",
        cma_kit_mongo::session::open_observed(session),
    )
    .await;
    if let Some(timing) = &mut timing {
        timing.finish(&barrier, None);
    }
    let barrier_sent = match barrier {
        Ok(sent) => sent,
        Err(error) => {
            // This was the first command. Server selection failed before it could
            // reach MongoDB, so there is no mutation to abort synchronously.
            let aborted = match barrier_cleanup(server_selection_failed(&error)) {
                BarrierCleanup::NothingSent => Ok(()),
                BarrierCleanup::Abort => {
                    transaction_phase("transaction_barrier", "abort", session.abort_guarded()).await
                }
            };
            if let Err(abort) = aborted {
                tracing::warn!(
                    phase = "snapshot_barrier",
                    driver_code = driver_code(&abort),
                    "ordinary work transaction abort was not acknowledged"
                );
            }
            return Err(TransactionStartError {
                phase: "snapshot_barrier",
                error,
                confirmed_fence_abort: false,
            });
        }
    };
    let fence_ran = match fence_current(session).await {
        Ok(ran) => ran,
        Err(error) => {
            let confirmed_fence_abort = match fence_cleanup(
                matches!(work_fence_abort, WorkFenceAbort::ConfirmWriteConflict),
                is_transaction_write_conflict(&error),
            ) {
                // The fence ran before the caller could send any commit. Observe
                // the explicit abort reply while the transaction is still attached.
                FenceCleanup::ConfirmAbort => confirm_precommit_abort(session).await,
                FenceCleanup::Abort => {
                    if let Err(abort) = session.abort_guarded().await {
                        tracing::warn!(
                            phase = "work_fence",
                            driver_code = driver_code(&abort),
                            "ordinary work transaction abort was not acknowledged"
                        );
                    }
                    false
                }
            };
            return Err(TransactionStartError {
                phase: "work_fence",
                error,
                confirmed_fence_abort,
            });
        }
    };
    Ok((barrier_sent, fence_ran))
}

// formal: no decision — Commit without an observer.
pub async fn commit_transaction(session: &mut ClientSession) -> CommitOutcome {
    commit_observed(session, || ()).await
}

// formal: core — Send no commit once the work authority has ended. | MongoDB driver and task local | The authority is read once before the first commit. | transaction_terminal::publication_rules::commit_admission
pub async fn commit_observed(
    session: &mut ClientSession,
    unknown: impl FnMut() + Send,
) -> CommitOutcome {
    match commit_admission(WorkAuthority::current().err()) {
        CommitAdmission::AbortUnsent(error) => {
            if let Err(abort) = session.abort_guarded().await {
                tracing::warn!(error = %abort, "expired work publication abort was not acknowledged");
            }
            CommitOutcome::Failed(Error::custom(error))
        }
        CommitAdmission::Send => commit_with(&mut GuardedCommit { session, unknown }).await,
    }
}

/// Only an acknowledged abort before any commit send releases durable custody.
pub enum PrecommitRefusal {
    Aborted(SandboxStoreError),
    AbortUnacknowledged(Error),
}

// formal: core — Refuse before any commit and release custody only after an acknowledged abort. | MongoDB driver and task local | The authority is read once before the first commit. precommit_refusal keeps custody after an unconfirmed abort. | transaction_terminal::publication_rules::commit_admission
pub async fn commit_transaction_with_refusal(
    session: &mut ClientSession,
) -> Result<CommitOutcome, PrecommitRefusal> {
    match commit_admission(WorkAuthority::current().err()) {
        CommitAdmission::AbortUnsent(refusal) => {
            let abort = abort_with_acknowledgment(session).await;
            Err(match precommit_refusal(refusal, abort) {
                Ok(refusal) => PrecommitRefusal::Aborted(refusal),
                Err(error) => PrecommitRefusal::AbortUnacknowledged(error),
            })
        }
        CommitAdmission::Send => Ok(commit_with(&mut GuardedCommit {
            session,
            unknown: || (),
        })
        .await),
    }
}

// formal: blocked — Accept only an unqualified success reply on the same session. | MongoDB driver | Decided by cma_kit_mongo::transactions::rules::abort_acknowledged. | transaction_publication::an_unanswered_abort_is_not_confirmed
pub async fn abort_with_acknowledgment(session: &mut ClientSession) -> Result<(), Error> {
    // The driver's convenience abort suppresses command failures. Observe the
    // reply on the same session and pinned route, then close local driver state.
    let guard = TerminalSession::borrow(session).await?;
    let reply = guard
        .session
        .client()
        .database("admin")
        .run_command(mongodb::bson::doc! {"abortTransaction":1_i32})
        .session(&mut *guard.session)
        .await;
    guard.disarm();
    let _ = session.abort_guarded().await;
    if acknowledged_abort_reply(&reply?) {
        return Ok(());
    }
    Err(Error::custom("precommit abort acknowledgment is uncertain"))
}

/// Close an unused transaction locally. Require acknowledgement if any command
/// could have opened it on MongoDB.
// formal: blocked — End the transaction at the selected local or server boundary. | MongoDB driver | transaction_terminal::publication_rules::abort_route | transaction_publication::only_a_used_transaction_sends_an_abort
pub async fn abort_with_activity(
    session: &mut ClientSession,
    barrier_sent: bool,
    fence_ran: bool,
    stage_entered: bool,
) -> Result<(), Error> {
    match abort_route(barrier_sent, fence_ran, stage_entered) {
        AbortRoute::Local => session.abort_guarded().await,
        AbortRoute::Acknowledge => abort_with_acknowledgment(session).await,
    }
}

/// The exact precommit transaction can already have been discarded by MongoDB.
// formal: core — An acknowledged abort or an already discarded transaction confirms the abort. | MongoDB driver | The driver supplies the abort result. | transaction_terminal::publication_rules::abort_confirmed
pub async fn confirm_precommit_abort(session: &mut ClientSession) -> bool {
    let abort = abort_with_acknowledgment(session).await;
    abort_confirmed(
        abort.is_ok(),
        abort.as_ref().is_err_and(is_confirmed_abort_error),
    )
}
