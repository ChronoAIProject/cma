use crate::store::transaction_terminal::{GuardedSession, GuardedTerminal as _};
use cma_core_store::credit_standing::owner_pause::episode_receipts::{
    credit_episode_evidence, credit_episode_expectations_complete,
    credit_episode_expectations_distinct, credit_episode_receipt_route, CreditEpisodeEvidence,
    CreditEpisodeReceipt, CreditEpisodeReceiptRoute,
};
use cma_core_store::credit_standing::CreditPreflight;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedTargetedControl, AgentResponseStatus, CommandLedgerError,
    CommandReservation, QueuedInterruptBinding, TargetedControlBinding, TargetedControlInspection,
    TargetedControlReservation,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::ClientSession;

use super::{reconcile_park, retry::CommandAdmissionRetries, ApplyError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_duplicate_key, is_transient,
    start_read_first_transaction, start_transaction, CommitOutcome, MongoSandboxStore,
};

mod apply;
pub(super) use apply::binding;
mod credit_stop;
pub(super) use credit_stop::retained_credit_stop;
mod fences;
mod plain;
pub(super) use plain::bind_plain_interrupt;
mod publication;
pub(super) use publication::recover_missed_interrupt;
pub(in crate::store) use publication::settle_published_interrupt;
mod settlement;
#[cfg(test)]
pub(in crate::store) use settlement::TurnInterruptPublication;

/// Check the actual capped deadline after the last fresh write. An already
/// committed receipt is recoverable regardless of how long ago it expired.
pub(super) fn require_live_cancel(record: &AdmittedAgentCommand) -> Result<(), CommandLedgerError> {
    if record.queue_expired(&layer2_core::now_rfc3339()) {
        return Err(CommandLedgerError::Conflict);
    }
    Ok(())
}

pub(super) struct TurnCancelAuthority<'a> {
    operation_key: &'a str,
    runtime_generation: u64,
}

fn read_turn_cancel<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, CommandLedgerError> {
    if !row.contains_key("turn_cancel") {
        return if row.contains_key("turn_cancel_outcome")
            || reconcile_park::stop_response_recheck(row).is_some()
        {
            Err(CommandLedgerError::Corrupt)
        } else {
            Ok(None)
        };
    }
    let binding = binding(row)?.ok_or(CommandLedgerError::Corrupt)?;
    let authority = apply::validate_cancel_receipt(row, control, &binding)?
        .ok_or(CommandLedgerError::Corrupt)?;
    Ok(Some((binding, authority)))
}

pub(in crate::store) fn matches_requested_stop(
    row: &Document,
    agent: &Agent,
    source: &AdmittedAgentCommand,
    id: &layer2_core::ids::AgentCommandId,
) -> bool {
    let Ok(control) = super::records::read(row) else {
        return false;
    };
    let Ok(Some((binding, authority))) = read_turn_cancel(row, &control) else {
        return false;
    };
    let Some(dispatch) = &control.work.dispatch else {
        return false;
    };
    let Some(operation) = &agent.conversation.operation else {
        return false;
    };
    control.status == AgentResponseStatus::InProgress
        && &binding.command_id == id
        && binding.agent_created_at == agent.created_at
        && binding.validate_response(&control, source).is_ok()
        && control.receipt.envelope.owner
            == (layer2_core::sandbox::agent_io::AgentOwner::Person {
                subject: agent.owner.clone(),
            })
        && !row.contains_key("turn_cancel_outcome")
        && !reconcile_park::parked(row)
        && reconcile_park::stop_response_recheck(row).is_none()
        && operation.intent.kind() == layer2_core::sandbox::AgentOperationKind::Interrupt
        && operation.state == layer2_core::sandbox::AgentOperationDelivery::WriteConfirmed
        && dispatch.operation_sequence == operation.sequence
        && dispatch.fenced_at == operation.dispatch_fenced_at
        && dispatch.turn_sequence == operation.turn_sequence
        && dispatch.runtime_generation == operation.runtime_generation
        && authority.runtime_generation == operation.runtime_generation
}

pub(super) fn validate_retained_cancel(
    row: &Document,
    control: &AdmittedAgentCommand,
) -> Result<(), CommandLedgerError> {
    if let Some((binding, authority)) = read_turn_cancel(row, control)? {
        saved_outcome(row, control, &binding, &authority)?;
    }
    Ok(())
}

// formal: blocked — Read the retained cancellation receipt and check the original Runtime generation before binding a dispatch. | BSON | The same generation rule accepts a missing legacy sidecar or an exact current generation. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::plain_stop_tests::replacement_generation_cannot_receive_the_pending_stop
pub(super) fn validate_cancel_dispatch(
    row: &Document,
    command: &AdmittedAgentCommand,
    agent: &Agent,
) -> Result<(), CommandLedgerError> {
    let cancel = read_turn_cancel(row, command)?;
    if let Some((binding, authority)) = &cancel {
        saved_outcome(row, command, binding, authority)?;
    }
    if !cma_core_store::agent_commands::command_custody_rules::interrupt_generation_matches(
        cancel.map(|(_, authority)| authority.runtime_generation),
        agent.conversation.runtime_generation,
    ) {
        return Err(CommandLedgerError::StaleClaim);
    }
    Ok(())
}

pub(super) async fn checked_cancel<'a>(
    store: &MongoSandboxStore,
    row: &'a Document,
    control: &AdmittedAgentCommand,
    session: Option<&mut ClientSession>,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, ApplyError> {
    let cancel = read_turn_cancel(row, control)?;
    if let Some((binding, authority)) = &cancel {
        if let Some(outcome) = saved_outcome(row, control, binding, authority)? {
            settlement::verify_retained_cutoff(store, control, binding, outcome, session).await?;
        }
    }
    Ok(cancel)
}

// formal: blocked — Verify all original targeted cutoffs in the Sandbox episode. | MongoDB driver | Use credit_episode_receipt_route and credit_episode_evidence on each committed row of the same session. | credit_pause_verifies_exact_settled_interrupt
pub(in crate::store) async fn verify_credit_episode(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    payer: &layer2_core::SubjectId,
    sandbox_key: &str,
    settled: &[crate::store::credit_stop::CreditInterruptReceipt],
) -> Result<bool, ApplyError> {
    use std::collections::HashMap;

    let mut expected: HashMap<_, _> = settled
        .iter()
        .map(|receipt| (&receipt.command, receipt))
        .collect();
    if !credit_episode_expectations_distinct(settled.len(), expected.len()) {
        return Err(CommandLedgerError::Invalid.into());
    }
    let mut cursor = store
        .agent_commands
        .find(doc! { "_id": { "$regex": format!("^cmd_credit_{sandbox_key}_") } })
        .session(&mut *session)
        .await?;
    while let Some(row) = cursor.next(&mut *session).await.transpose()? {
        let control = super::records::read(&row)?;
        let envelope = &control.receipt.envelope;
        let Some(saved) = credit_stop::retained_credit_stop(&row, &control)? else {
            // The prefix is a lookup hint. Only the committed reservation participates.
            continue;
        };
        let Some((binding, authority)) = read_turn_cancel(&row, &control)? else {
            return Err(CommandLedgerError::Corrupt.into());
        };
        let expected_receipt =
            expected
                .get(&envelope.command_id)
                .map(|receipt| CreditEpisodeReceipt {
                    agent: receipt.agent.as_str(),
                    born_at: &receipt.agent_created_at,
                    turn: receipt.turn,
                    generation: receipt.agent_runtime_generation,
                });
        match credit_episode_receipt_route(
            payer.as_str(),
            saved.payer.as_str(),
            credit_stop::retryable_refusal(&row, &control),
            expected_receipt,
            CreditEpisodeReceipt {
                agent: envelope.agent_id.as_str(),
                born_at: &binding.agent_created_at,
                turn: binding.turn_sequence,
                generation: authority.runtime_generation,
            },
        ) {
            CreditEpisodeReceiptRoute::WrongPayer => return Err(CommandLedgerError::Corrupt.into()),
            CreditEpisodeReceiptRoute::ReceiptChanged => return Ok(false),
            CreditEpisodeReceiptRoute::UndispatchedRefusal => continue,
            CreditEpisodeReceiptRoute::ConsumeReceipt => {
                let _ = expected.remove(&envelope.command_id);
            }
            CreditEpisodeReceiptRoute::UnlistedControl => {}
        }
        match credit_episode_evidence(
            saved_outcome(&row, &control, &binding, &authority)?,
            control.status.is_terminal(),
        ) {
            CreditEpisodeEvidence::Cutoff(outcome) => {
                settlement::verify_retained_cutoff(
                    store,
                    &control,
                    &binding,
                    outcome,
                    Some(&mut *session),
                )
                .await?;
            }
            CreditEpisodeEvidence::TerminalSource => {
                if !super::reconcile::credit_source_drained(
                    store,
                    &control,
                    &binding,
                    &saved,
                    authority.runtime_generation,
                    session,
                )
                .await?
                {
                    return Ok(false);
                }
            }
            CreditEpisodeEvidence::Pending => return Ok(false),
        }
    }
    Ok(credit_episode_expectations_complete(expected.len()))
}

fn saved_outcome<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
    authority: &TurnCancelAuthority<'_>,
) -> Result<Option<&'a Document>, CommandLedgerError> {
    if control.status != AgentResponseStatus::Completed {
        return if row.contains_key("turn_cancel_outcome") {
            Err(CommandLedgerError::Corrupt)
        } else {
            Ok(None)
        };
    }
    let Ok(outcome) = row.get_document("turn_cancel_outcome") else {
        tracing::warn!(command_id = %binding.command_id, "Completed Stop Response requires cutoff repair");
        return Err(CommandLedgerError::Corrupt);
    };
    let positive = |field| {
        outcome
            .get_i64(field)
            .ok()
            .and_then(|v| u64::try_from(v).ok())
    };
    let mut after = control.receipt.event_cursor;
    if let Some(dispatch) = &control.work.dispatch {
        after = after.max(dispatch.operation_sequence);
    }
    if let Some(observation) = &control.work.observation {
        after = after.max(observation.event_cursor);
    }
    if outcome.get_str("op_id").ok() != Some(authority.operation_key)
        || positive("op_fence").is_none_or(|fence| fence == 0)
        || positive("event_cursor").is_none_or(|seq| seq <= after)
        || positive("turn_sequence") != Some(binding.turn_sequence)
        || positive("runtime_generation") != Some(authority.runtime_generation)
        || outcome
            .get_str("at")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_none()
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(Some(outcome))
}

pub(super) async fn read_checked_command(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let command = super::records::read(row)?;
    checked_cancel(store, row, &command, None)
        .await
        .map_err(read_error)?;
    Ok(command)
}

pub(super) async fn read_optional_command(
    store: &MongoSandboxStore,
    row: Option<Document>,
) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    match row {
        Some(row) => read_checked_command(store, &row).await.map(Some),
        None => Ok(None),
    }
}

fn read_error(error: ApplyError) -> CommandLedgerError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(_) => CommandLedgerError::Unavailable,
    }
}

pub(super) async fn park_lost_cancel(
    store: &MongoSandboxStore,
    row: &Document,
    control: &AdmittedAgentCommand,
    agent: &Agent,
    cancel: Option<&(TargetedControlBinding, TurnCancelAuthority<'_>)>,
    session: &mut ClientSession,
) -> Result<Option<reconcile_park::Block>, ApplyError> {
    let Some((binding, authority)) = cancel else {
        return Ok(None);
    };
    let reason = if agent.created_at != binding.agent_created_at
        || !agent.status.is_live()
        || agent.conversation.runtime_generation != Some(authority.runtime_generation)
    {
        reconcile_park::Reason::StopResponseRuntimeReplaced
    } else if agent.conversation.active_turn != Some(binding.turn_sequence) {
        reconcile_park::Reason::StopResponseTurnChanged
    } else {
        let response = store
            .agent_commands
            .find_one(doc! {"_id": binding.response_command_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(CommandLedgerError::Corrupt)?;
        let response = super::records::read(&response)?;
        binding.validate_response(control, &response)?;
        if response
            .work
            .dispatch
            .as_ref()
            .is_none_or(|dispatch| dispatch.runtime_generation != authority.runtime_generation)
        {
            return Err(CommandLedgerError::Corrupt.into());
        }
        if !response.status.is_terminal() {
            return Ok(None);
        }
        reconcile_park::Reason::StopResponseSourceSettled
    };
    // Losing this exact target is irreversible. The control write serializes
    // against cutoff publication and leaves the response, lane and budget alone.
    reconcile_park::block(store, row, reason, None, None, session)
        .await
        .map(Some)
}

pub(super) async fn read_receipt(
    store: &MongoSandboxStore,
    scope: &str,
    key_sha256: &str,
) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
    let Some(document) = store
        .agent_commands
        .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?
    else {
        return Ok(None);
    };
    let record = read_checked_command(store, &document).await?;
    let binding = binding(&document)?.ok_or(CommandLedgerError::Corrupt)?;
    binding.validate(&record)?;
    Ok(Some(AdmittedTargetedControl { record, binding }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Lookup,
    Reserve,
    Inspect,
}

/// Compose targeted admission with another command without committing either
/// half independently. All existing target, authority and resource fences apply.
pub(super) async fn reserve_in_session(
    store: &MongoSandboxStore,
    request: &TargetedControlReservation,
    replacement: Option<&CommandReservation>,
    queued: Option<&QueuedInterruptBinding>,
    credit: Option<&CreditPreflight>,
    session: &mut mongodb::ClientSession,
) -> Result<(AdmittedTargetedControl, Option<Box<AdmittedAgentCommand>>), ApplyError> {
    match apply::apply(
        store,
        request,
        Mode::Reserve,
        replacement,
        queued,
        credit,
        None,
        session,
    )
    .await?
    {
        (TargetedControlInspection::Existing(value), message) => Ok((*value, message)),
        _ => Err(CommandLedgerError::Corrupt.into()),
    }
}

pub(super) async fn run(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
    create: bool,
) -> Result<Option<AdmittedTargetedControl>, CommandLedgerError> {
    let mode = if create { Mode::Reserve } else { Mode::Lookup };
    Ok(match execute(store, request, mode).await? {
        TargetedControlInspection::Existing(existing) => Some(*existing),
        TargetedControlInspection::Missing
        | TargetedControlInspection::MissingAfterOutputAdvance
        | TargetedControlInspection::NotAdmitted => None,
    })
}

pub(super) async fn inspect(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
) -> Result<TargetedControlInspection, CommandLedgerError> {
    execute(store, request, Mode::Inspect).await
}

async fn execute(
    store: &MongoSandboxStore,
    request: TargetedControlReservation,
    mode: Mode,
) -> Result<TargetedControlInspection, CommandLedgerError> {
    request.validate()?;
    let credit = if mode == Mode::Reserve {
        super::retry::credit_preflight(store, &request.command).await
    } else {
        None
    };
    let mut retries = CommandAdmissionRetries::with_deadline(
        request.command.authority_deadline,
        request.retry_deadline,
    );
    let mut attempt = 0_u32;
    while retries.next().await {
        attempt = attempt.saturating_add(1);
        request.command.require_current_authority()?;
        // Local Agent writers already use this scheduler. Waiting here keeps
        // the control transaction from repeatedly losing the same document
        // lock while preserving the existing authority/retry deadline.
        let _writer = if store.agent_control_write_coordination {
            match store
                .agent_writes
                .lock_until(&request.command.envelope.agent_id, retries.deadline())
                .await
            {
                Some(writer) => Some(writer),
                None => break,
            }
        } else {
            None
        };
        request.command.require_current_authority()?;
        let mut session = store
            .client
            .start_session()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        // A binding can write its authority fence before the resource read.
        // Otherwise the resource aggregate itself establishes the snapshot.
        if request.command.binding.is_some() {
            start_transaction(&mut session).await
        } else {
            start_read_first_transaction(&mut session).await
        }
        .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut session = GuardedSession::new(session, true);
        let result = match apply::apply(
            store,
            &request,
            mode,
            None,
            None,
            credit.as_ref(),
            None,
            &mut session,
        )
        .await
        {
            Ok((result, _)) => result,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                record_outcome("other_refused", attempt);
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
                session.disarm();
                if is_confirmed_body_retry(&error) {
                    tracing::warn!(
                        agent_id = %request.command.envelope.agent_id,
                        response_id = %request.target.response_id,
                        ?mode, attempt,
                        transient = is_transient(&error),
                        duplicate_key = is_duplicate_key(&error),
                        database_code = database_code(&error),
                        "response control transaction retry"
                    );
                    continue;
                }
                record_outcome("other_refused", attempt);
                return Err(CommandLedgerError::Unavailable);
            }
        };
        if let Err(error) = request.command.require_current_authority() {
            let _ = session.abort_guarded().await;
            session.disarm();
            record_outcome("other_refused", attempt);
            return Err(error);
        }
        let mut session = session.disarm();
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => {
                let outcome = match &result {
                    TargetedControlInspection::NotAdmitted => "not_admitted",
                    TargetedControlInspection::Existing(_)
                    | TargetedControlInspection::Missing
                    | TargetedControlInspection::MissingAfterOutputAdvance => "committed",
                };
                record_outcome(outcome, attempt);
                return Ok(result);
            }
            CommitOutcome::Retry(error) => {
                trace_rejection(&request, "commit", ApplyError::Driver(error));
                continue;
            }
            // Same-key recovery reads the command and sidecar atomically even
            // after the original response completes.
            CommitOutcome::Unknown(_) => {
                record_outcome("commit_unknown", attempt);
                return Err(CommandLedgerError::Unavailable);
            }
            CommitOutcome::Failed(_) => {
                record_outcome("commit_failed", attempt);
                return Err(CommandLedgerError::Unavailable);
            }
        }
    }
    tracing::warn!(
        agent_id = %request.command.envelope.agent_id,
        response_id = %request.target.response_id,
        ?mode,
        "response control transaction retries exhausted"
    );
    record_outcome("conflict_exhausted", attempt);
    // A busy store leaves the exact intent recoverable. Only an expired
    // authority deadline or a domain refusal should become a conflict.
    request.command.require_current_authority()?;
    Err(CommandLedgerError::ControlBusy)
}

fn record_outcome(outcome: &'static str, attempts: u32) {
    metrics::counter!("cma_agent_control_admission_total", "outcome" => outcome).increment(1);
    metrics::histogram!("cma_agent_control_admission_attempts").record(attempts as f64);
}

fn trace_rejection(
    request: &TargetedControlReservation,
    stage: &'static str,
    error: ApplyError,
) -> ApplyError {
    match &error {
        ApplyError::Domain(reason) => tracing::warn!(
            agent_id = %request.command.envelope.agent_id,
            response_id = %request.target.response_id,
            expected_agent_revision = request.command.expected_agent_revision,
            observed_agent_revision = request.observed_agent_revision,
            stage,
            code = reason.code(),
            "response control admission refused"
        ),
        ApplyError::Driver(reason) => tracing::warn!(
            agent_id = %request.command.envelope.agent_id,
            response_id = %request.target.response_id,
            expected_agent_revision = request.command.expected_agent_revision,
            observed_agent_revision = request.observed_agent_revision,
            stage,
            transient = is_transient(reason),
            duplicate_key = is_duplicate_key(reason),
            database_code = database_code(reason),
            "response control admission database failure"
        ),
    }
    error
}

fn database_code(error: &mongodb::error::Error) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        ErrorKind::Command(command) => Some(command.code),
        _ => None,
    }
}
