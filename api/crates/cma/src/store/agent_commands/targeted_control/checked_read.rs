use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError, TargetedControlBinding,
};
use mongodb::{bson::Document, ClientSession};

use super::{apply, binding, reconcile_park, settlement, ApplyError, MongoSandboxStore};

pub(in crate::store::agent_commands) struct TurnCancelAuthority<'a> {
    pub(super) operation_key: &'a str,
    pub(super) runtime_generation: u64,
}

pub(super) fn read_turn_cancel<'a>(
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

pub(in crate::store::agent_commands) fn validate_retained_cancel(
    row: &Document,
    control: &AdmittedAgentCommand,
) -> Result<(), CommandLedgerError> {
    if let Some((binding, authority)) = read_turn_cancel(row, control)? {
        saved_outcome(row, control, &binding, &authority)?;
    }
    Ok(())
}

pub(in crate::store::agent_commands) async fn checked_cancel<'a>(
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

pub(in crate::store::agent_commands) async fn read_checked_command(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let command = super::records::read(row)?;
    checked_cancel(store, row, &command, None)
        .await
        .map_err(read_error)?;
    Ok(command)
}

pub(in crate::store::agent_commands) async fn read_optional_command(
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
