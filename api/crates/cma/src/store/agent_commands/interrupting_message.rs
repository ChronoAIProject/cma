use crate::store::transaction_terminal::GuardedTerminal as _;
use futures_util::TryStreamExt;
use layer2_core::sandbox::agent_io::{
    AdmittedInterruptingMessage, CommandLedgerError, CommandReservationResult,
    InterruptingMessageReservation,
};
use mongodb::bson::{doc, Bson};
use mongodb::ClientSession;

use super::{records, reserve, retry::CommandAdmissionRetries, targeted_control, ApplyError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, start_transaction, CommitOutcome,
    MongoSandboxStore,
};

pub(super) async fn run(
    store: &MongoSandboxStore,
    request: InterruptingMessageReservation,
) -> Result<AdmittedInterruptingMessage, CommandLedgerError> {
    request.validate()?;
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
        start_transaction(&mut session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let result = match apply(store, &request, &mut session).await {
            Ok(result) => result,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                if is_confirmed_body_retry(&error) {
                    continue;
                }
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.require_current_authority() {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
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
    session: &mut ClientSession,
) -> Result<AdmittedInterruptingMessage, ApplyError> {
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
    let existing = match (control, message) {
        (Some(control), Some(message)) => {
            let binding = targeted_control::binding(control)?;
            request.replay_records(records::read(control)?, binding, records::read(message)?)?;
            true
        }
        (None, None) if rows.is_empty() => false,
        _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
    };
    drop(rows);
    // Replay still writes current resource fences and verifies its original
    // response binding. Fresh creation also fences the still-active source.
    let (control, revision) =
        targeted_control::reserve_in_session(store, &request.control, session).await?;
    // Both halves commit together and replay checks the replacement's live binding.
    let mut replacement = request.message.clone();
    if !existing {
        // The control just proved the original revision and bound the exact target
        // in this transaction. Both inserts use the same snapshot and commit.
        replacement.expected_agent_revision = revision;
    }
    let message = match (
        existing,
        reserve::apply(store, &replacement, session).await?,
    ) {
        (false, CommandReservationResult::Created(message))
        | (true, CommandReservationResult::Existing(message)) => message,
        _ => return Err(CommandLedgerError::IdempotencyConflict.into()),
    };
    let pair = request.replay(control, *message)?;
    if !existing {
        targeted_control::require_live_cancel(&pair.control.record)?;
    }
    Ok(pair)
}
