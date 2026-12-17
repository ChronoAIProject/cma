//! Agent Manager transaction isolation, publication fencing and terminal commands.
use crate::store::member_write_diagnostics::{driver_code, CommandTiming};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::transaction_terminal::TerminalSession;
use cma_am_mongo_primitives::transactions::{
    commit_with, CommitFailure, CommitOperation, CommitResolution,
};
use mongodb::error::{Error, ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT};
use mongodb::options::{ReadConcern, WriteConcern};
use mongodb::ClientSession;

pub use cma_am_mongo_primitives::transactions::{
    is_confirmed_body_retry, is_duplicate_key, is_transient,
};

pub(crate) type CommitOutcome = CommitResolution<Error>;

/// Bounded jittered backoff for confirmed-aborted transient Mongo transactions.
pub(in crate::store) fn transient_retry_delay(attempt: usize) -> std::time::Duration {
    use std::sync::atomic::{AtomicU64, Ordering};
    static JITTER: AtomicU64 = AtomicU64::new(0);
    if attempt == 0 {
        return std::time::Duration::ZERO;
    }
    let base_ms = 10_u64 << (attempt - 1).min(3);
    let jitter_ms = JITTER.fetch_add(1, Ordering::Relaxed) % 8;
    std::time::Duration::from_millis(base_ms + jitter_ms)
}

struct GuardedCommit<'a> {
    session: &'a mut ClientSession,
    observe_checkpoint: bool,
}

impl CommitOperation for GuardedCommit<'_> {
    type Error = Error;

    async fn commit(&mut self) -> Result<(), CommitFailure<Error>> {
        let result = self
            .session
            .commit_guarded()
            .await
            .map_err(CommitFailure::from);
        if self.observe_checkpoint && matches!(result, Err(CommitFailure::Unknown(_))) {
            crate::telemetry::agent_output::terminal::commit_retry(
                layer3_adapter::terminal_observation::Outcome::UnknownCommit,
            );
        }
        result
    }
}

pub(crate) async fn start_transaction(session: &mut ClientSession) -> Result<(), Error> {
    start_transaction_with_phase(session, WorkFenceAbort::BestEffort)
        .await
        .map_err(|failure| failure.error)
}

/// Start a snapshot transaction whose very first command is read-only.
/// Skips the extra `aggregate: 1` barrier RTT when no scoped work-publication
/// write precedes caller reads. Callers must arm `GuardedSession` across the first
/// command until the transaction aborts or commits.
pub(in crate::store) async fn start_read_first_transaction(
    session: &mut ClientSession,
) -> Result<(), Error> {
    if crate::store::work_publication::is_scoped() {
        return start_transaction(session).await;
    }
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
}

pub(in crate::store) struct TransactionStartError {
    pub(in crate::store) phase: &'static str,
    pub(in crate::store) error: Error,
    pub(in crate::store) confirmed_fence_abort: bool,
}

pub(in crate::store) enum WorkFenceAbort {
    BestEffort,
    ConfirmWriteConflict,
}

pub(in crate::store) async fn start_transaction_with_phase(
    session: &mut ClientSession,
    work_fence_abort: WorkFenceAbort,
) -> Result<(), TransactionStartError> {
    session
        .start_transaction()
        .read_concern(ReadConcern::snapshot())
        .write_concern(WriteConcern::majority())
        .await
        .map_err(|error| TransactionStartError {
            phase: "transaction_start",
            error,
            confirmed_fence_abort: false,
        })?;
    // Read before the work-publication fence's Sandbox or Workspace write.
    let mut timing = CommandTiming::start("transaction_snapshot", Some(session.id()));
    let barrier = crate::store::contention::transaction_phase(
        "transaction_barrier",
        "read",
        crate::store::transaction_barrier::open(session),
    )
    .await;
    if let Some(timing) = &mut timing {
        timing.finish(&barrier, None);
    }
    if let Err(error) = barrier {
        // This was the first command. Server selection failed before it could
        // reach MongoDB, so there is no mutation to abort synchronously.
        let aborted = if crate::store::contention::server_selection_failed(&error) {
            Ok(())
        } else {
            crate::store::contention::transaction_phase(
                "transaction_barrier",
                "abort",
                session.abort_guarded(),
            )
            .await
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
    if let Err(error) = crate::store::work_publication::fence_current(session).await {
        let confirmed_fence_abort =
            if matches!(work_fence_abort, WorkFenceAbort::ConfirmWriteConflict)
                && is_transaction_write_conflict(&error)
            {
                // The fence ran before the caller could send any commit. Observe
                // the explicit abort reply while the transaction is still attached.
                confirm_precommit_abort(session).await
            } else {
                if let Err(abort) = session.abort_guarded().await {
                    tracing::warn!(
                        phase = "work_fence",
                        driver_code = driver_code(&abort),
                        "ordinary work transaction abort was not acknowledged"
                    );
                }
                false
            };
        return Err(TransactionStartError {
            phase: "work_fence",
            error,
            confirmed_fence_abort,
        });
    }
    Ok(())
}

pub(crate) async fn commit_transaction(session: &mut ClientSession) -> CommitOutcome {
    commit_guarded(session, false).await
}

pub(in crate::store) async fn commit_checkpoint(session: &mut ClientSession) -> CommitOutcome {
    commit_guarded(session, true).await
}

async fn commit_guarded(session: &mut ClientSession, observe_checkpoint: bool) -> CommitOutcome {
    if let Err(error) = layer2_core::sandbox::store::WorkAuthority::current() {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(error = %abort, "expired work publication abort was not acknowledged");
        }
        return CommitOutcome::Failed(Error::custom(error));
    }
    commit_with(&mut GuardedCommit {
        session,
        observe_checkpoint,
    })
    .await
}

/// Only an acknowledged abort before any commit send releases durable custody.
pub(in crate::store) enum PrecommitRefusal {
    Aborted(layer2_core::sandbox::store::SandboxStoreError),
    AbortUnacknowledged(Error),
}

pub(in crate::store) async fn commit_transaction_with_refusal(
    session: &mut ClientSession,
) -> Result<CommitOutcome, PrecommitRefusal> {
    if let Err(refusal) = layer2_core::sandbox::store::WorkAuthority::current() {
        return Err(match abort_with_acknowledgment(session).await {
            Ok(()) => PrecommitRefusal::Aborted(refusal),
            Err(error) => PrecommitRefusal::AbortUnacknowledged(error),
        });
    }
    Ok(commit_with(&mut GuardedCommit {
        session,
        observe_checkpoint: false,
    })
    .await)
}

pub(in crate::store) async fn abort_with_acknowledgment(
    session: &mut ClientSession,
) -> Result<(), Error> {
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

pub(in crate::store) fn is_transaction_write_conflict(error: &Error) -> bool {
    const WRITE_CONFLICT: i32 = 112;
    let code = match error.kind.as_ref() {
        ErrorKind::Command(command) => command.code,
        ErrorKind::Write(WriteFailure::WriteError(write)) => write.code,
        _ => return false,
    };
    code == WRITE_CONFLICT && is_confirmed_body_retry(error)
}

/// The exact precommit transaction can already have been discarded by MongoDB.
pub(in crate::store) async fn confirm_precommit_abort(session: &mut ClientSession) -> bool {
    const NO_SUCH_TRANSACTION: i32 = 251;
    match abort_with_acknowledgment(session).await {
        Ok(()) => true,
        Err(error) => {
            !error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT)
                && matches!(error.kind.as_ref(), ErrorKind::Command(command)
                    if command.code == NO_SUCH_TRANSACTION)
        }
    }
}

fn acknowledged_abort_reply(reply: &mongodb::bson::Document) -> bool {
    use mongodb::bson::Bson;
    !reply.contains_key("writeConcernError")
        && !reply.contains_key("errorLabels")
        && (matches!(reply.get("ok"), Some(Bson::Int32(1) | Bson::Int64(1)))
            || matches!(reply.get("ok"), Some(Bson::Double(value)) if *value == 1.0))
}

#[cfg(test)]
#[path = "sandbox_mongo_transactions_tests.rs"]
mod tests;
