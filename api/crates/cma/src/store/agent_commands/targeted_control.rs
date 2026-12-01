use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AdmittedTargetedControl, AgentResponseStatus, CommandLedgerError,
    TargetedControlBinding, TargetedControlInspection, TargetedControlReservation,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::{doc, Document};
use mongodb::error::{ErrorKind, WriteFailure};
use mongodb::ClientSession;

use super::{reconcile_park, retry::CommandAdmissionRetries, ApplyError};
use crate::store::sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_duplicate_key, is_transient, start_transaction,
    CommitOutcome, MongoSandboxStore,
};

mod apply;
mod fences;
mod settlement;
pub(in crate::store) use settlement::TurnInterruptPublication;

pub(super) struct TurnCancelAuthority<'a> {
    operation_key: &'a str,
    runtime_generation: u64,
}

fn read_turn_cancel<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, CommandLedgerError> {
    if !row.contains_key("turn_cancel") {
        return Ok(None);
    }
    let binding = apply::binding(row)?.ok_or(CommandLedgerError::Corrupt)?;
    let authority = apply::validate_cancel_receipt(row, control, &binding)?
        .ok_or(CommandLedgerError::Corrupt)?;
    Ok(Some((binding, authority)))
}

pub(super) fn cancel_for_reconciliation<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, CommandLedgerError> {
    let cancel = read_turn_cancel(row, control)?;
    if let Some((binding, authority)) = &cancel {
        require_saved_outcome(row, control, binding, authority)?;
    }
    Ok(cancel)
}

fn require_saved_outcome(
    row: &Document,
    control: &AdmittedAgentCommand,
    binding: &TargetedControlBinding,
    authority: &TurnCancelAuthority<'_>,
) -> Result<(), CommandLedgerError> {
    if control.status != AgentResponseStatus::Completed {
        return if row.contains_key("turn_cancel_outcome") {
            Err(CommandLedgerError::Corrupt)
        } else {
            Ok(())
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
    if outcome.get_str("op_id").ok() != Some(authority.operation_key)
        || positive("op_fence").is_none_or(|fence| fence == 0)
        || positive("event_cursor").is_none_or(|seq| seq <= control.receipt.event_cursor)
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
    Ok(())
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
    let record = super::records::read(&document)?;
    let binding = apply::binding(&document)?.ok_or(CommandLedgerError::Corrupt)?;
    binding.validate(&record)?;
    if let Some(authority) = apply::validate_cancel_receipt(&document, &record, &binding)? {
        require_saved_outcome(&document, &record, &binding, &authority)?;
    }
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
    session: &mut mongodb::ClientSession,
) -> Result<AdmittedTargetedControl, ApplyError> {
    match apply::apply(store, request, Mode::Reserve, session).await? {
        TargetedControlInspection::Existing(value) => Ok(*value),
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
        start_transaction(&mut session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let result = match apply::apply(store, &request, mode, &mut session).await {
            Ok(result) => result,
            Err(ApplyError::Domain(error)) => {
                let _ = session.abort_guarded().await;
                record_outcome("other_refused", attempt);
                return Err(error);
            }
            Err(ApplyError::Driver(error)) => {
                let _ = session.abort_guarded().await;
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
            record_outcome("other_refused", attempt);
            return Err(error);
        }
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
