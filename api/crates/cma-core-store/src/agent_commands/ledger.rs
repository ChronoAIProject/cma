//! Command-only reads and writes on the caller's transaction.
use cma_kit_mongo::signed;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{
        AdmittedAgentCommand, AgentResponseStatus, CommandLane, CommandLedgerError,
    },
};
use mongodb::{
    bson::{doc, Document},
    options::UpdateOneModel,
    ClientSession,
};

use super::{
    lane_records,
    ledger_rules::{interruption_revisions, queued_input_row, sole_operation_row},
    records, ApplyError,
};
use crate::{worktrees::rules::cas_matched_one, CoreStore, DOCUMENT_SCHEMA_VERSION};

/// Interrupt one unfinished command, and return the filter and the update that
/// store it. The caller requires exactly one match.
// formal: core — Cancel one unfinished command and write its successor over the stored revision. | Command ledger | Keep the evidence of the interruption with the command. A revision that MongoDB cannot hold is corruption. | agent_commands::ledger_rules::interruption_revisions
pub(super) fn interruption_write(
    command: &mut AdmittedAgentCommand,
    evidence: &Document,
) -> Result<(Document, Document), CommandLedgerError> {
    let (revision, next) =
        interruption_revisions(command.revision).ok_or(CommandLedgerError::Corrupt)?;
    command.revision = next;
    command.status = AgentResponseStatus::Cancelled;
    command.work.lease = None;
    command.work.failure = None;
    let mut fields = records::document(command)?;
    fields.remove("_id");
    records::set_status(&mut fields, records::INTERRUPTED)?;
    fields.insert("interruption", evidence.clone());
    Ok((
        doc! {
            "_id": command.receipt.envelope.command_id.as_str(),
            "revision": revision,
            "status": { "$in": records::UNFINISHED },
            "channel_history_seal": { "$exists": false },
        },
        doc! { "$set": fields, "$unset": { "model_budget_failure": "", "admission_capacity_failure": "" } },
    ))
}

impl CoreStore {
    // formal: core — Read the queued commands of an Agent in order and list the input that its owner may still change. | agent_commands::ledger_rules::queued_input_row
    pub async fn list_queued_inputs(
        &self,
        agent_id: &layer2_core::AgentId,
    ) -> Result<Vec<AdmittedAgentCommand>, CommandLedgerError> {
        use futures_util::TryStreamExt;
        let rows = self.command_rows();
        let mut cursor = rows
            .find(doc! { "agent_id": agent_id.as_str(), "status": records::claimable_status_filter() })
            .sort(doc! { "agent_order": 1 })
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let mut result = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            let record = records::read(&document)?;
            if queued_input_row(
                layer2_core::sandbox::agent_io::queued_cancellation_eligible(&record),
                layer2_core::sandbox::agent_io::queued_input_editable_actor(&record),
                result.len(),
                layer2_core::sandbox::agent_io::MAX_COMMAND_QUEUE_CAPACITY as usize,
            )
            .map_err(|()| CommandLedgerError::Corrupt)?
            {
                result.push(record);
            }
        }
        Ok(result)
    }

    // formal: blocked — Build the existing lane subset update for a caller-owned bulk write. | BSON driver | Keep the lane key and encoded fields. | command_row_authority::ledger_updates_name_their_row_and_revision
    pub fn command_lane_update(
        &self,
        command: &AdmittedAgentCommand,
        lane: &CommandLane,
    ) -> Result<UpdateOneModel, ApplyError> {
        Ok(UpdateOneModel::builder()
            .namespace(self.command_lanes().namespace())
            .filter(doc! { "_id": command.receipt.envelope.agent_id.as_str() })
            .update(doc! { "$set": lane_records::fields(lane)? })
            .build())
    }

    // formal: blocked — Build the existing command revision update for a caller-owned bulk write. | BSON driver | Keep the history marker and revision predicates. | command_row_authority::ledger_updates_name_their_row_and_revision
    pub fn command_row_update(
        &self,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
    ) -> Result<UpdateOneModel, ApplyError> {
        // Terminal Trigger projection is completed by the scoped transaction root.
        // Dispatch binding and reconciliation already have dispatch evidence;
        // queued input edits are nonterminal and require no first-message event.
        let mut fields = records::document(command)?;
        fields.remove("_id");
        Ok(UpdateOneModel::builder()
            .namespace(self.command_rows().namespace())
            .filter(doc! {
                "_id": command.receipt.envelope.command_id.as_str(),
                "channel_history_seal": {"$exists": false},
                "revision": signed(expected_revision, "command revision")
                    .map_err(|_| CommandLedgerError::Corrupt)?,
            })
            .update(doc! { "$set": fields })
            .build())
    }

    // formal: core — Write one lane on the caller's session. Any count other than one match is a conflict. | worktrees::rules::cas_matched_one
    pub async fn write_command_lane_in_session(
        &self,
        command: &AdmittedAgentCommand,
        lane: &CommandLane,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let model = self.command_lane_update(command, lane)?;
        let result = self
            .command_lanes()
            .update_one(model.filter, model.update)
            .session(session)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Write one command at its expected revision on the caller's session. Any count other than one match is a conflict. | worktrees::rules::cas_matched_one
    pub async fn write_command_row_in_session(
        &self,
        command: &AdmittedAgentCommand,
        expected_revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let model = self.command_row_update(command, expected_revision)?;
        let result = self
            .command_rows()
            .update_one(model.filter, model.update)
            .session(session)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Cancel one unfinished command at its stored revision in the caller's transaction. Any count other than one match is a conflict. | worktrees::rules::cas_matched_one
    pub async fn interrupt_command_in_session(
        &self,
        command: &mut AdmittedAgentCommand,
        evidence: &Document,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let (filter, update) = interruption_write(command, evidence)?;
        let result = self
            .command_rows()
            .update_one(filter, update)
            .session(&mut *tx)
            .await?;
        if !cas_matched_one(result.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: core — Fence one source command at its stored revision in the caller's transaction. Any count other than one match is a conflict. | worktrees::rules::cas_matched_one
    pub async fn fence_queued_cancellation_source_in_session(
        &self,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let revision = signed(response.revision, "source command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let changed = self.command_rows().update_one(doc! {"_id": response.receipt.envelope.command_id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": revision}, doc! {"$inc": {"queued_cancellation_fence": 1_i64}}).session(session).await?;
        if !cas_matched_one(changed.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade. | command_row_authority::a_command_read_returns_the_driver_error
    pub async fn admitted_command_row(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade. | command_row_authority::a_command_read_returns_the_driver_error
    pub async fn external_event_command_row(
        &self,
        key: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "external_event_key": key })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade. | command_row_authority::a_command_read_returns_the_driver_error
    pub async fn response_command_row(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "response_id": id.as_str() })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade. | command_row_authority::a_command_read_returns_the_driver_error
    pub async fn command_row(
        &self,
        id: &AgentCommandId,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "_id": id.as_str() })
            .await
    }

    // formal: core — Read at most two commands of one dispatch operation and return the only one. | agent_commands::ledger_rules::sole_operation_row
    pub async fn operation_command_row(
        &self,
        agent_id: &layer2_core::AgentId,
        operation_sequence: u64,
    ) -> Result<Option<Document>, CommandLedgerError> {
        use futures_util::TryStreamExt;
        let sequence =
            i64::try_from(operation_sequence).map_err(|_| CommandLedgerError::Invalid)?;
        let rows = self.command_rows();
        let mut cursor = rows
            .find(doc! {
                "agent_id": agent_id.as_str(), "record.work.dispatch.operation_sequence": sequence,
            })
            .limit(2)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let first = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let second = cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        sole_operation_row(first, second).map_err(|()| CommandLedgerError::Corrupt)
    }
}
