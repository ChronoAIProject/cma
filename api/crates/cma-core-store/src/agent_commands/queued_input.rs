//! Edit one queued message in its own transaction.

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::sandbox::agent_io::{
    CommandLedgerError, QueuedInputOutcome, QueuedInputReservation,
};

use super::{
    queued_cancellation::{
        rules::{next_attempt, AttemptEnd, NextAttempt},
        QueuedInputEffects,
    },
    ApplyError,
};
use crate::{
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        guarded::GuardedTerminal as _,
        publication::{commit_transaction, start_transaction, CommitOutcome},
    },
    CoreStore,
};

mod apply;

impl CoreStore {
    // formal: core — Edit one queued message, and start again only after an attempt that certainly wrote nothing. | MongoDB driver and command ledger | Require the caller's authority before the transaction and again before its commit. A refusal is passed forward after the abort; a stale observation is reported only after an acknowledged abort. | agent_commands::queued_cancellation::rules::next_attempt
    pub async fn edit_queued_input(
        &self,
        effects: &impl QueuedInputEffects,
        request: QueuedInputReservation,
    ) -> Result<QueuedInputOutcome, CommandLedgerError> {
        request.validate()?;
        for _ in 0..TRANSACTION_ATTEMPTS {
            request.cancellation.command.require_current_authority()?;
            let mut session = self
                .command_rows()
                .client()
                .start_session()
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            start_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let applied = self
                .edit_queued_input_in_session(effects, &request, &mut session)
                .await;
            let end = match applied {
                Ok(QueuedInputOutcome::StaleObservation) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(|_| CommandLedgerError::Unavailable)?;
                    return Ok(QueuedInputOutcome::StaleObservation);
                }
                Ok(result) => {
                    if let Err(error) = request.cancellation.command.require_current_authority() {
                        let _ = session.abort_guarded().await;
                        return Err(error);
                    }
                    match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => return Ok(result),
                        CommitOutcome::Retry(_) => AttemptEnd::CommitAborted,
                        CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                            AttemptEnd::CommitUncertain
                        }
                    }
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    match error {
                        ApplyError::Domain(error) => return Err(error),
                        ApplyError::Driver(error) => AttemptEnd::Driver {
                            transient: is_transient(&error),
                            duplicate: is_duplicate_key(&error),
                        },
                    }
                }
            };
            match next_attempt(end) {
                NextAttempt::AfterYield => tokio::task::yield_now().await,
                NextAttempt::AtOnce => {}
                NextAttempt::Unavailable => return Err(CommandLedgerError::Unavailable),
            }
        }
        Err(CommandLedgerError::Conflict)
    }
}
