//! Run one lifecycle write in a bounded, measured transaction.

use super::phase_write_rules::{
    abort_awaits_reply, acknowledged_outcome, phase_next, phase_outcome, readback_outcome,
    write_result, MeasuredOutcome, PhaseNext, PhaseResult,
};
use super::ApplyError;
use crate::sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts;
use crate::transaction_terminal::publication::{
    commit_transaction, confirm_precommit_abort, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;
use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::ClientSession;

/// The caller's recorder for one lifecycle transaction.
pub trait TransactionMeasurement: Send {
    fn finish(self, outcome: MeasuredOutcome);
}

/// A known result, or an open session for the readback of an unknown commit.
pub enum PhaseWrite<T, M> {
    Known(Confirmed<T>),
    Unknown {
        session: Box<ClientSession>,
        error: mongodb::error::Error,
        applied: T,
        measurement: M,
    },
}

// formal: blocked — Measure whether the readback found the write and return its result unchanged. | async trait and MongoDB driver error | Decided by sandbox_transactions::phase_write_rules::readback_outcome. | phase_write::a_readback_is_measured_by_its_result
pub fn finish_readback<T>(
    measurement: impl TransactionMeasurement,
    result: Result<T, SandboxStoreError>,
) -> Result<T, SandboxStoreError> {
    measurement.finish(readback_outcome(result.is_ok()));
    result
}

impl CoreStore {
    /// Repeat a write whose transaction is known to have no effect.
    // formal: blocked — Start, write and commit within the bounded attempts. | MongoDB driver, async closure and clock | Decided by sandbox_storage::retirement_receipt::rules::retirement_receipt_attempts, sandbox_transactions::phase_write_rules::write_result, sandbox_transactions::phase_write_rules::phase_next and sandbox_transactions::phase_write_rules::phase_outcome. | phase_write::a_transaction_that_never_starts_runs_no_write
    pub async fn run_phase_write<P: Sync, T: Send, M: TransactionMeasurement>(
        &self,
        phases: &P,
        ctx: &OperationContext,
        measure: impl Fn() -> M + Send,
        write: impl for<'tx> Fn(
                &'tx P,
                &'tx OperationContext,
                &'tx mut ClientSession,
            ) -> BoxFuture<'tx, Result<Confirmed<T>, ApplyError>>
            + Send,
    ) -> Result<PhaseWrite<T, M>, SandboxStoreError> {
        let mut last_error = None;
        for attempt in retirement_receipt_attempts() {
            contention_backoff(attempt).await;
            let client = self.database().client();
            let mut session = client.start_session().await.map_err(unavailable)?;
            let measurement = measure();
            if let Err(error) = start_transaction(&mut session).await {
                let result = PhaseResult::StartFailed {
                    transient: is_transient(&error),
                };
                measurement.finish(phase_outcome(result));
                if phase_next(result) == PhaseNext::Retry {
                    last_error = Some(error);
                    continue;
                }
                return Err(unavailable(error));
            }
            let written = write(phases, ctx, &mut session).await;
            let result = observe_write(&written);
            let outcome = phase_outcome(result);
            let applied = match (phase_next(result), written) {
                (PhaseNext::Commit, Ok(Confirmed::Applied(applied))) => applied,
                (PhaseNext::Retry, Err(ApplyError::Driver(error))) => {
                    let _ = abort_attempt(&mut session, Some(measurement), outcome).await;
                    last_error = Some(error);
                    continue;
                }
                (_, Ok(known)) => {
                    abort_attempt(&mut session, Some(measurement), outcome)
                        .await
                        .map_err(unavailable)?;
                    return Ok(PhaseWrite::Known(known));
                }
                (_, Err(error)) => {
                    let _ = abort_attempt(&mut session, Some(measurement), outcome).await;
                    return Err(store_error(error));
                }
            };
            let committed = commit_transaction(&mut session).await;
            let result = observe_commit(&committed);
            match (phase_next(result), committed) {
                (_, CommitOutcome::Committed) => {
                    measurement.finish(phase_outcome(result));
                    return Ok(PhaseWrite::Known(Confirmed::Applied(applied)));
                }
                (PhaseNext::ReadBack, CommitOutcome::Unknown(error)) => {
                    return Ok(PhaseWrite::Unknown {
                        session: Box::new(session),
                        error,
                        applied,
                        measurement,
                    });
                }
                (PhaseNext::Retry, CommitOutcome::Retry(error)) => {
                    measurement.finish(phase_outcome(result));
                    last_error = Some(error);
                }
                (
                    _,
                    CommitOutcome::Unknown(error)
                    | CommitOutcome::Retry(error)
                    | CommitOutcome::Failed(error),
                ) => {
                    measurement.finish(phase_outcome(result));
                    return Err(unavailable(error));
                }
            }
        }
        Err(unavailable(
            last_error.expect("each phase retry records its error"),
        ))
    }
}

// formal: core — Name the result of the write from its confirmation or the driver's own error. | sandbox_transactions::phase_write_rules::write_result
pub fn observe_write<T>(written: &Result<Confirmed<T>, ApplyError>) -> PhaseResult {
    write_result(
        written.as_ref().map_err(driver_error),
        |error: &mongodb::error::Error| is_transient(error),
    )
}

// formal: core — Name a failure before the commit by the driver's own error. | sandbox_transactions::phase_write_rules::write_result
pub(crate) fn observe_failure(error: &ApplyError) -> PhaseResult {
    write_result::<(), _>(Err(driver_error(error)), |error: &mongodb::error::Error| {
        is_transient(error)
    })
}

#[doc(hidden)]
// formal: blocked — Borrow the error of the driver. | MongoDB driver error | Decided by sandbox_transactions::phase_write_rules::write_result and sandbox_transactions::aggregate_commit::rules::body_failure. | stored_kinds::every_error_keeps_its_kind_and_text
pub fn driver_error(error: &ApplyError) -> Option<&mongodb::error::Error> {
    match error {
        ApplyError::Driver(error) => Some(error),
        ApplyError::Domain(_) => None,
    }
}

// formal: blocked — Name the result of the commit. | MongoDB driver error | Decided by sandbox_transactions::phase_write_rules::phase_next. | phase_write::every_result_has_one_continuation
pub fn observe_commit(committed: &CommitOutcome) -> PhaseResult {
    match committed {
        CommitOutcome::Committed => PhaseResult::Committed,
        CommitOutcome::Unknown(_) => PhaseResult::CommitUnknown,
        CommitOutcome::Retry(_) => PhaseResult::CommitAborted,
        CommitOutcome::Failed(_) => PhaseResult::CommitFailed,
    }
}

/// End one attempt that sends no commit.
///
/// A known answer follows a successful transaction opener. Observe the terminal
/// reply and close the live driver transaction. The caller's answer stays the
/// same when MongoDB did not acknowledge the abort.
// formal: blocked — Abort the attempt and measure what its reply confirms. | MongoDB driver | Decided by sandbox_transactions::phase_write_rules::abort_awaits_reply and sandbox_transactions::phase_write_rules::acknowledged_outcome. | phase_write::an_unanswered_abort_keeps_the_answer_and_is_unconfirmed
pub async fn abort_attempt<M: TransactionMeasurement>(
    session: &mut ClientSession,
    measurement: Option<M>,
    outcome: impl Into<MeasuredOutcome>,
) -> mongodb::error::Result<()> {
    let Some(measurement) = measurement else {
        return session.abort_guarded().await;
    };
    let outcome = outcome.into();
    if abort_awaits_reply(outcome) {
        let acknowledged = confirm_precommit_abort(session).await;
        measurement.finish(acknowledged_outcome(outcome, acknowledged));
        return Ok(());
    }
    let result = session.abort_guarded().await;
    measurement.finish(outcome);
    result
}

#[doc(hidden)]
// formal: blocked — Return the store error or the text of the driver error. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
pub fn store_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

// formal: no decision — Keep the text of the driver error.
pub fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
