use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, CommandLedgerError, TargetedControlBinding,
};
use mongodb::{bson::Document, ClientSession};

use super::{reconcile_park, settlement, ApplyError, MongoSandboxStore};
pub(in crate::store::agent_commands) use cma_core_store::command_lookup::TurnCancelAuthority;
use cma_core_store::command_lookup::{self, saved_outcome};

pub(super) fn read_turn_cancel<'a>(
    row: &'a Document,
    control: &AdmittedAgentCommand,
) -> Result<Option<(TargetedControlBinding, TurnCancelAuthority<'a>)>, CommandLedgerError> {
    command_lookup::read_turn_cancel(row, control, stop_response_needs_receipt)
}

pub(in crate::store::agent_commands) async fn read_checked_command(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    command_lookup::read_checked(
        row,
        crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
        store,
        stop_response_needs_receipt,
        verify_lookup_cutoff,
    )
    .await
}

fn stop_response_needs_receipt(row: &Document) -> bool {
    reconcile_park::stop_response_recheck(row).is_some()
}

fn verify_lookup_cutoff<'a>(
    store: &'a MongoSandboxStore,
    command: &'a AdmittedAgentCommand,
    binding: &'a TargetedControlBinding,
    outcome: &'a Document,
) -> command_lookup::CutoffVerification<'a> {
    Box::pin(async move {
        settlement::verify_retained_cutoff(store, command, binding, outcome, None)
            .await
            .map_err(read_error)
    })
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
