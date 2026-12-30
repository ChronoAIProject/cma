//! Prepare interrupted command records for a caller-owned retirement batch.

use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandLedgerError,
};
use mongodb::bson::{doc, Document};

pub mod rules;

use crate::command_records;

// formal: core — Use a verified revision transition and retain the original interruption predicate. | retirement_command_settlement::rules::interrupt_revision
pub fn interrupt_write(
    command: &mut AdmittedAgentCommand,
    evidence: &Document,
    schema_version: i64,
) -> Result<(Document, Document), CommandLedgerError> {
    let (revision, next) =
        rules::interrupt_revision(command.revision).ok_or(CommandLedgerError::Corrupt)?;
    command.revision = next;
    command.status = AgentResponseStatus::Cancelled;
    command.work.lease = None;
    command.work.failure = None;
    let mut fields = command_records::document(command, schema_version)?;
    fields.remove("_id");
    command_records::set_status(&mut fields, command_records::INTERRUPTED)?;
    fields.insert("interruption", evidence.clone());
    Ok((
        doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "revision": revision,
            "status": { "$in": command_records::UNFINISHED },
            "channel_history_seal": { "$exists": false },
        },
        doc! {
            "$set": fields,
            "$unset": {
                "model_budget_failure": "",
                "admission_capacity_failure": "",
            },
        },
    ))
}
