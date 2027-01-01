//! Withdraw one queued message in a transaction of its own, under the permission of its owner's member.

use std::future::Future;

use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::{
    ids::AgentId,
    sandbox::agent_io::{
        CommandLedgerError, QueuedCancellationOutcome, QueuedCancellationReservation,
    },
};
use mongodb::bson::Timestamp;

use super::ApplyError;
use crate::{
    agent_log_segments::{terminal::Receipt, transaction_scope::TransactionScope},
    sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS,
    transaction_terminal::{
        guarded::{with_member_permit, AdmittedTransaction, GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, CommitOutcome},
    },
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{next_withdrawal, NextWithdrawal, WithdrawalEnd};

type Withdrawn = (QueuedCancellationOutcome, Option<Receipt>);

/// Steps of a withdrawal whose owners are outside this crate.
pub trait WithdrawalEffects: Sync {
    /// The member whose permission a write needs while its owner runs elsewhere.
    fn owner_member(&self, agent: &AgentId) -> Option<String>;

    /// Open a session, with the member's permit if one is asked for.
    fn open_withdrawal<'a>(
        &'a self,
        member: Option<&'a str>,
    ) -> impl Future<
        Output = Result<(GuardedSession, Option<AdmittedTransaction>), CommandLedgerError>,
    > + Send
           + 'a;

    /// Withdraw the message and end its row in the log on this transaction.
    fn withdraw<'a>(
        &'a self,
        request: &'a QueuedCancellationReservation,
        scope: &'a mut TransactionScope<'_>,
    ) -> impl Future<Output = Result<Withdrawn, ApplyError>> + Send + 'a;

    /// Whether the rows of this receipt are stored since the given time.
    fn receipt_is_stored<'a>(
        &'a self,
        receipt: Option<&'a Receipt>,
        at: Option<Timestamp>,
    ) -> impl Future<Output = Result<bool, CommandLedgerError>> + Send + 'a;
}

/// What one attempt leaves for the time after its permit is released.
enum Attempt {
    Committed(QueuedCancellationOutcome),
    Ended(WithdrawalEnd),
    Unknown(Withdrawn, Option<Timestamp>),
}

impl CoreStore {
    // formal: core — Withdraw one queued message, and start again only after an attempt that certainly wrote nothing. | MongoDB driver, member admission and command ledger | Ask for the member once. Require the caller's authority before every attempt and before its commit. An unknown commit is read back after the permit is released, and a refusal is passed forward after the abort. | agent_commands::queued_withdrawal::rules::next_withdrawal
    pub async fn withdraw_queued_response(
        &self,
        effects: &impl WithdrawalEffects,
        request: QueuedCancellationReservation,
    ) -> Result<QueuedCancellationOutcome, CommandLedgerError> {
        request.validate()?;
        let member = effects.owner_member(&request.command.envelope.agent_id);
        for _ in 0..TRANSACTION_ATTEMPTS {
            request.command.require_current_authority()?;
            let (mut session, admission) = effects.open_withdrawal(member.as_deref()).await?;
            let attempt = with_member_permit(
                admission,
                attempt_withdrawal(effects, &request, &mut session),
            )
            .await?;
            let (end, result) = match attempt {
                Attempt::Committed(result) => return Ok(result),
                Attempt::Ended(end) => (end, None),
                Attempt::Unknown((result, receipt), at) => {
                    let stored = effects.receipt_is_stored(receipt.as_ref(), at).await?;
                    (WithdrawalEnd::CommitUnknown { stored }, Some(result))
                }
            };
            match next_withdrawal(end) {
                NextWithdrawal::AfterYield => tokio::task::yield_now().await,
                NextWithdrawal::AtOnce => {}
                NextWithdrawal::Answer => return result.ok_or(CommandLedgerError::Unavailable),
                NextWithdrawal::Unavailable => return Err(CommandLedgerError::Unavailable),
            }
        }
        Err(CommandLedgerError::Conflict)
    }
}

// formal: no decision — Run one transaction and report how it ended; a refusal is passed forward after the abort.
async fn attempt_withdrawal(
    effects: &impl WithdrawalEffects,
    request: &QueuedCancellationReservation,
    session: &mut GuardedSession,
) -> Result<Attempt, CommandLedgerError> {
    let mut scope = TransactionScope::start(session)
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    let applied = Box::pin(effects.withdraw(request, &mut scope)).await;
    let session = scope.release();
    let withdrawn = match applied {
        Ok(withdrawn) => withdrawn,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return match error {
                ApplyError::Domain(error) => Err(error),
                ApplyError::Driver(error) => Ok(Attempt::Ended(WithdrawalEnd::Driver {
                    transient: is_transient(&error),
                    duplicate: is_duplicate_key(&error),
                })),
            };
        }
    };
    if let Err(error) = request.command.require_current_authority() {
        let _ = session.abort_guarded().await;
        return Err(error);
    }
    Ok(match commit_transaction(session).await {
        CommitOutcome::Committed => Attempt::Committed(withdrawn.0),
        CommitOutcome::Retry(_) => Attempt::Ended(WithdrawalEnd::CommitAborted),
        CommitOutcome::Unknown(_) => Attempt::Unknown(withdrawn, session.operation_time()),
        CommitOutcome::Failed(_) => Attempt::Ended(WithdrawalEnd::CommitFailed),
    })
}
