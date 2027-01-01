//! Interrupt a running turn and put one message behind it, in one transaction.

use std::future::Future;

use cma_kit_mongo::transactions::is_confirmed_body_retry;
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedInterruptingMessage, AdmittedQueuedInterrupt, CommandLedgerError,
    CommandReservation, CommandReservationResult, InterruptingMessageReservation,
    QueuedInterruptBinding, QueuedInterruptReservation,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use super::{
    queued_interrupt::retained_promotion,
    records,
    targeted_control::{
        require_live_cancel,
        rules::{next_control, ControlEnd, NextControl},
        ControlAttempts as _, ControlEffects,
    },
    turn_cancel::binding,
    ApplyError,
};
use crate::{
    transaction_terminal::{
        guarded::{GuardedSession, GuardedTerminal as _},
        publication::{commit_transaction, start_read_first_transaction, CommitOutcome},
    },
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

use rules::{pair_answer, pair_message, stored_pair, PairAnswer, PairMessage, StoredPair};

/// Steps of an interrupting message whose owners are outside this crate.
pub trait InterruptingMessageEffects: ControlEffects {
    /// Reserve the message as an ordinary command, or return the stored one.
    fn reserve_message<'a>(
        &'a self,
        command: &'a CommandReservation,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<CommandReservationResult, ApplyError>> + Send + 'a;
}

enum Admission {
    Pair(Box<AdmittedInterruptingMessage>),
    Queued(Box<AdmittedQueuedInterrupt>),
}

impl CoreStore {
    // formal: no decision — Admit the pair without a queued message; an answer that names one is corruption.
    pub async fn reserve_interrupting_message(
        &self,
        effects: &impl InterruptingMessageEffects,
        request: InterruptingMessageReservation,
    ) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
        request.validate()?;
        match self.admit_pair(effects, &request, None).await? {
            Admission::Pair(pair) => Ok(*pair),
            Admission::Queued(_) => Err(CommandLedgerError::Corrupt),
        }
    }

    // formal: no decision — Admit the pair that promotes a queued message; an answer without it is corruption.
    pub async fn reserve_queued_interrupt(
        &self,
        effects: &impl InterruptingMessageEffects,
        request: QueuedInterruptReservation,
    ) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
        request.validate()?;
        match self
            .admit_pair(effects, &request.pair, Some(&request))
            .await?
        {
            Admission::Queued(result) => Ok(*result),
            Admission::Pair(_) => Err(CommandLedgerError::Corrupt),
        }
    }

    // formal: core — Admit an interruption with its message in one transaction, and start again only after an attempt that certainly wrote nothing. | MongoDB driver and command ledger | Require the authority of both before the wait for local writers, before the transaction and before its commit. A refusal is passed forward after the abort. | agent_commands::targeted_control::rules::next_control
    async fn admit_pair(
        &self,
        effects: &impl InterruptingMessageEffects,
        request: &InterruptingMessageReservation,
        queued: Option<&QueuedInterruptReservation>,
    ) -> Result<Admission, CommandLedgerError> {
        let mut attempts = effects.control_attempts(&request.control);
        while attempts.next().await {
            request.require_current_authority()?;
            // Both halves are reserved in this transaction, so it waits once
            // for the local writers of the Agent.
            let agent = &request.control.command.envelope.agent_id;
            let Some(_writer) = effects.control_writer(agent, attempts.deadline()).await else {
                break;
            };
            request.require_current_authority()?;
            let mut session = self
                .command_rows()
                .client()
                .start_session()
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            // The first operation reads both command scopes before any write.
            start_read_first_transaction(&mut session)
                .await
                .map_err(|_| CommandLedgerError::Unavailable)?;
            let mut session = GuardedSession::new(session, true);
            let applied = self
                .apply_pair(effects, request, queued, &mut session)
                .await;
            let end = match applied {
                Ok(result) => {
                    if let Err(error) = request.require_current_authority() {
                        let _ = session.abort_guarded().await;
                        session.disarm();
                        return Err(error);
                    }
                    let mut session = session.disarm();
                    match commit_transaction(&mut session).await {
                        CommitOutcome::Committed => return Ok(result),
                        CommitOutcome::Retry(_) => ControlEnd::CommitAborted,
                        // The same original key recovers both records.
                        CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                            ControlEnd::CommitUncertain
                        }
                    }
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    session.disarm();
                    match error {
                        ApplyError::Domain(error) => return Err(error),
                        ApplyError::Driver(error) => ControlEnd::Driver {
                            certainly_aborted: is_confirmed_body_retry(&error),
                        },
                    }
                }
            };
            match next_control(end) {
                NextControl::Again => {}
                NextControl::Unavailable => return Err(CommandLedgerError::Unavailable),
            }
        }
        request.require_current_authority()?;
        Err(CommandLedgerError::ControlBusy)
    }

    // formal: core — Reserve both halves of a new pair, or repeat the stored pair of the same request. | MongoDB driver and command ledger | Withdraw a promoted message before the capacity of the new pair is taken, then reserve the control and the message. A repeated control still fences the current resources. Also decided by agent_commands::interrupting_message::rules::stored_pair, agent_commands::interrupting_message::rules::pair_answer. | agent_commands::interrupting_message::rules::pair_message
    async fn apply_pair(
        &self,
        effects: &impl InterruptingMessageEffects,
        request: &InterruptingMessageReservation,
        queued: Option<&QueuedInterruptReservation>,
        session: &mut ClientSession,
    ) -> Result<Admission, ApplyError> {
        let (existing, promotion) = self.stored_halves(request, queued, session).await?;
        let source = match (queued, &promotion) {
            (Some(intent), Some(binding)) => Some(
                self.promoted_source_in_session(effects, intent, binding, existing, session)
                    .await?,
            ),
            (None, None) => None,
            _ => return Err(CommandLedgerError::Corrupt.into()),
        };
        let replacement = (!existing).then_some(&request.message);
        let (control, reserved) = self
            .reserve_control_in_session(
                effects,
                &request.control,
                replacement,
                promotion.as_ref(),
                session,
            )
            .await?;
        let origin = pair_message(existing, reserved.is_some());
        let message = match (origin, reserved) {
            (PairMessage::Reserved, Some(message)) => message,
            (PairMessage::Repeat, _) => {
                match effects.reserve_message(&request.message, session).await? {
                    CommandReservationResult::Existing(message) => message,
                    _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
                }
            }
            _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
        };
        let pair = request.replay(control, *message)?;
        let mut step = pair_answer(origin, None);
        if step == PairAnswer::AskClock {
            let live = require_live_cancel(&pair.control.record).is_ok();
            step = pair_answer(origin, Some(live));
        }
        if step != PairAnswer::Return {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(answer(pair, (queued, promotion, source), existing)?)
    }

    // formal: core — Read both halves under their scopes and compare a stored pair with the request. | MongoDB driver and BSON | Compare the unchanged intent before any check of the current target, also after the turn has ended. Neither half of an older request can be completed to a pair. | agent_commands::interrupting_message::rules::stored_pair
    async fn stored_halves(
        &self,
        request: &InterruptingMessageReservation,
        queued: Option<&QueuedInterruptReservation>,
        session: &mut ClientSession,
    ) -> Result<(bool, Option<QueuedInterruptBinding>), ApplyError> {
        let scopes = [request.control.command.scope(), request.message.scope()];
        let filter =
            doc! { "scope": { "$in": &scopes[..] }, "key_sha256": &request.message.key_sha256 };
        let rows: Vec<Document> = self
            .command_rows()
            .find(filter)
            .session(&mut *session)
            .await?
            .stream(&mut *session)
            .try_collect()
            .await?;
        let [control, message] = scopes.each_ref().map(|scope| row_of_scope(&rows, scope));
        let pair = stored_pair(control.is_some(), message.is_some(), rows.is_empty());
        match (pair, control, message) {
            (StoredPair::Repeat, Some(control), Some(message)) => {
                let target = binding(control)?;
                request.replay_records(records::read(control)?, target, records::read(message)?)?;
                Ok((true, retained_promotion(control, queued)?))
            }
            (StoredPair::New, _, _) => {
                let promotion = queued.map(QueuedInterruptReservation::binding_for);
                Ok((false, promotion.transpose()?))
            }
            _ => Err(CommandLedgerError::IdempotencyConflict.into()),
        }
    }
}

/// The unique index bounds the result to two rows. MongoDB equality also
/// matches symbols and array elements in malformed older documents.
// formal: no decision — Find the row that the query matched under this scope, compared as MongoDB compares it.
#[doc(hidden)]
pub fn row_of_scope<'a>(rows: &'a [Document], scope: &str) -> Option<&'a Document> {
    let matches = |value: &Bson| value.as_str().or_else(|| value.as_symbol()) == Some(scope);
    rows.iter().find(|row| match row.get("scope") {
        Some(Bson::Array(values)) => values.iter().any(matches),
        value => value.is_some_and(matches),
    })
}

type Promotion<'a> = (
    Option<&'a QueuedInterruptReservation>,
    Option<QueuedInterruptBinding>,
    Option<AdmittedAgentCommand>,
);

// formal: no decision — Give the pair back with the message that it promoted; Layer 2 compares a repeated promotion.
fn answer(
    pair: AdmittedInterruptingMessage,
    (queued, promotion, source): Promotion<'_>,
    existing: bool,
) -> Result<Admission, CommandLedgerError> {
    match (queued, source) {
        (Some(intent), Some(source)) => {
            let result = if existing {
                intent.replay(pair, promotion, source)?
            } else {
                intent.bind(pair, source)?
            };
            Ok(Admission::Queued(Box::new(result)))
        }
        (None, None) => Ok(Admission::Pair(Box::new(pair))),
        _ => Err(CommandLedgerError::Corrupt),
    }
}
