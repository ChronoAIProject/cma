use super::*;
use crate::store::sandbox_mongo::confirm_precommit_abort;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::telemetry::work::lifecycle::{Transaction, TransactionOutcome};
use futures_util::future::BoxFuture;

pub(in crate::store::sandbox_transactions) enum PhaseWrite<T> {
    Known(Confirmed<T>),
    Unknown {
        session: Box<ClientSession>,
        error: mongodb::error::Error,
        applied: T,
        measurement: Transaction,
    },
}

pub(in crate::store::sandbox_transactions) fn finish_readback<T>(
    measurement: Transaction,
    result: Result<T, SandboxStoreError>,
) -> Result<T, SandboxStoreError> {
    measurement.finish(if result.is_ok() {
        TransactionOutcome::ConfirmedByReadback
    } else {
        TransactionOutcome::Unconfirmed
    });
    result
}

impl MongoSandboxPhases<'_> {
    pub(in crate::store::sandbox_transactions) async fn run_phase_write<T: Send>(
        &self,
        ctx: &OperationContext,
        phase: TransactionPhase,
        write: impl for<'tx> Fn(
                &'tx Self,
                &'tx OperationContext,
                &'tx mut ClientSession,
            ) -> BoxFuture<'tx, Result<Confirmed<T>, ApplyError>>
            + Send,
    ) -> Result<PhaseWrite<T>, SandboxStoreError> {
        let mut last_error = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            let measurement = Transaction::begin(ctx.lease.op_kind, phase);
            match start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) if is_transient(&error) => {
                    measurement.finish(TransactionOutcome::Aborted);
                    last_error = Some(error);
                    continue;
                }
                Err(error) => {
                    measurement.finish(TransactionOutcome::Unconfirmed);
                    return Err(unavailable(error));
                }
            }
            let applied = match write(self, ctx, &mut session).await {
                Ok(Confirmed::Applied(applied)) => applied,
                Ok(refusal) => {
                    let outcome = if matches!(refusal, Confirmed::Replayed(_)) {
                        TransactionOutcome::ConfirmedByReadback
                    } else {
                        TransactionOutcome::Refused
                    };
                    abort_attempt(&mut session, Some(measurement), outcome)
                        .await
                        .map_err(unavailable)?;
                    return Ok(PhaseWrite::Known(refusal));
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ =
                        abort_attempt(&mut session, Some(measurement), TransactionOutcome::Aborted)
                            .await;
                    last_error = Some(error);
                    continue;
                }
                Err(error) => {
                    let _ = abort_attempt(
                        &mut session,
                        Some(measurement),
                        TransactionOutcome::Unconfirmed,
                    )
                    .await;
                    return Err(domain_error(error));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    measurement.finish(TransactionOutcome::Committed);
                    return Ok(PhaseWrite::Known(Confirmed::Applied(applied)));
                }
                CommitOutcome::Unknown(error) => {
                    return Ok(PhaseWrite::Unknown {
                        session: Box::new(session),
                        error,
                        applied,
                        measurement,
                    });
                }
                CommitOutcome::Retry(error) => {
                    measurement.finish(TransactionOutcome::Aborted);
                    last_error = Some(error);
                }
                CommitOutcome::Failed(error) => {
                    measurement.finish(TransactionOutcome::Unconfirmed);
                    return Err(unavailable(error));
                }
            }
        }
        Err(unavailable(
            last_error.expect("each phase retry records its error"),
        ))
    }
}

pub(in crate::store) async fn abort_attempt(
    session: &mut ClientSession,
    measurement: Option<Transaction>,
    outcome: TransactionOutcome,
) -> mongodb::error::Result<()> {
    let Some(measurement) = measurement else {
        return session.abort_guarded().await;
    };
    if matches!(
        outcome,
        TransactionOutcome::Refused | TransactionOutcome::ConfirmedByReadback
    ) {
        // The refusal follows a successful transaction opener. Observe the
        // terminal reply and close the live driver transaction without changing
        // the caller's refusal result if Mongo did not acknowledge the abort.
        let acknowledged = confirm_precommit_abort(session).await;
        measurement.finish(if acknowledged {
            outcome
        } else {
            TransactionOutcome::Unconfirmed
        });
        return Ok(());
    }
    let result = session.abort_guarded().await;
    measurement.finish(outcome);
    result
}
