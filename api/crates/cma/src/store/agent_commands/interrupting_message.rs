use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
use cma_core_store::credit_standing::CreditPreflight;
use futures_util::TryStreamExt;
use layer2_core::sandbox::agent_io::{
    AdmittedInterruptingMessage, AdmittedQueuedInterrupt, CommandLedgerError,
    CommandReservationResult, InterruptingMessageReservation, QueuedInterruptReservation,
};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

use super::{records, reserve, retry::CommandAdmissionRetries, targeted_control, ApplyError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_read_first_transaction, CommitOutcome,
    MongoSandboxStore,
};

mod queued;

enum Admission {
    Pair(Box<AdmittedInterruptingMessage>),
    Queued(Box<AdmittedQueuedInterrupt>),
}

pub(super) async fn run(
    store: &MongoSandboxStore,
    request: InterruptingMessageReservation,
) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
    request.validate()?;
    match execute(store, &request, None).await? {
        Admission::Pair(pair) => Ok(*pair),
        Admission::Queued(_) => Err(CommandLedgerError::Corrupt),
    }
}

pub(super) async fn queued(
    store: &MongoSandboxStore,
    request: QueuedInterruptReservation,
) -> Result<AdmittedQueuedInterrupt, CommandLedgerError> {
    request.validate()?;
    match execute(store, &request.pair, Some(&request)).await? {
        Admission::Queued(result) => Ok(*result),
        Admission::Pair(_) => Err(CommandLedgerError::Corrupt),
    }
}

async fn execute(
    store: &MongoSandboxStore,
    request: &InterruptingMessageReservation,
    queued: Option<&QueuedInterruptReservation>,
) -> Result<Admission, CommandLedgerError> {
    let credit = store
        .credit_preflight_for_sandbox(&request.message.parent.sandbox_id)
        .await
        .ok()
        .flatten();
    let mut retries = CommandAdmissionRetries::with_deadline(
        request.control.command.authority_deadline,
        request.control.retry_deadline,
    );
    while retries.next().await {
        request.require_current_authority()?;
        // `reserve_in_session` composes the control and message reservations
        // in this transaction, so the outer admission owns the Agent lock.
        let _writer = if store.agent_control_write_coordination {
            match store
                .agent_writes
                .lock_until(
                    &request.control.command.envelope.agent_id,
                    retries.deadline(),
                )
                .await
            {
                Some(writer) => Some(writer),
                None => break,
            }
        } else {
            None
        };
        request.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        // The first operation reads both command scopes before any writes.
        start_read_first_transaction(&mut session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut session = GuardedSession::new(session, true);
        let result = match apply(store, request, queued, credit.as_ref(), &mut session).await {
            Ok(result) => result,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                if is_confirmed_body_retry(&error) {
                    continue;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.require_current_authority() {
            let _ = session.abort_guarded().await;
            session.disarm();
            return Err(error);
        }
        let mut session = session.disarm();
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(result),
            CommitOutcome::Retry(_) => continue,
            // The same original key recovers both records after ambiguity.
            CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                return Err(CommandLedgerError::Unavailable)
            }
        }
    }
    request.require_current_authority()?;
    Err(CommandLedgerError::ControlBusy)
}

async fn apply(
    store: &MongoSandboxStore,
    request: &InterruptingMessageReservation,
    queued: Option<&QueuedInterruptReservation>,
    credit: Option<&CreditPreflight>,
    session: &mut ClientSession,
) -> Result<Admission, ApplyError> {
    let scopes = [request.control.command.scope(), request.message.scope()];
    let filter =
        doc! { "scope": { "$in": &scopes[..] }, "key_sha256": &request.message.key_sha256 };
    let rows: Vec<_> = store
        .agent_commands
        .find(filter)
        .session(&mut *session)
        .await?
        .stream(&mut *session)
        .try_collect()
        .await?;
    // The unique index bounds the result to two rows. Mongo equality also
    // matches symbols and array elements in malformed legacy documents.
    let [control, message] = scopes.each_ref().map(|scope| {
        let matches = |v: &Bson| v.as_str().or_else(|| v.as_symbol()) == Some(scope.as_str());
        rows.iter().find(|row| match row.get("scope") {
            Some(Bson::Array(values)) => values.iter().any(matches),
            value => value.is_some_and(matches),
        })
    });
    // Neither legacy half can be upgraded into a pair. Compare immutable
    // intent before current target checks, including after the turn has ended.
    let (existing, binding) = match (control, message) {
        (Some(control), Some(message)) => {
            let binding = targeted_control::binding(control)?;
            request.replay_records(records::read(control)?, binding, records::read(message)?)?;
            (true, queued::retained(control, queued)?)
        }
        (None, None) if rows.is_empty() => (
            false,
            queued
                .map(QueuedInterruptReservation::binding_for)
                .transpose()?,
        ),
        _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
    };
    drop(rows);
    // Consume before reserving capacity. Both the release and the next two
    // orders use this transaction's lane, including any unrelated lease.
    let source = match (queued, &binding) {
        (Some(intent), Some(binding)) => {
            Some(queued::source(store, intent, binding, existing, session).await?)
        }
        (None, None) => None,
        _ => return Err(CommandLedgerError::Corrupt.into()),
    };
    // Replay still writes current resource fences and verifies its original
    // response binding. Fresh creation also fences the still-active source.
    let (control, message) = targeted_control::reserve_in_session(
        store,
        &request.control,
        (!existing).then_some(&request.message),
        binding.as_ref(),
        credit,
        session,
    )
    .await?;
    let message = match (existing, message) {
        (false, Some(message)) => message,
        (true, None) => {
            let CommandReservationResult::Existing(message) =
                reserve::apply(store, &request.message, session).await?
            else {
                return Err(CommandLedgerError::IdempotencyConflict.into());
            };
            message
        }
        _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
    };
    let pair = request.replay(control, *message)?;
    if !existing {
        targeted_control::require_live_cancel(&pair.control.record)?;
    }
    match (queued, source) {
        (Some(intent), Some(source)) => {
            let result = if existing {
                intent.replay(pair, binding, source)?
            } else {
                intent.bind(pair, source)?
            };
            Ok(Admission::Queued(Box::new(result)))
        }
        (None, None) => Ok(Admission::Pair(Box::new(pair))),
        _ => Err(CommandLedgerError::Corrupt.into()),
    }
}
