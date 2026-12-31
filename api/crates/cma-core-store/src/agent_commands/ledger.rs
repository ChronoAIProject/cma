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
    options::{ReadConcern, ReadPreference, UpdateOneModel},
    ClientSession,
};

use super::{lane_records, records, ApplyError, READBACK_BUDGET};
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

impl CoreStore {
    // formal: blocked — Read the original queued-command page and decode each retained BSON record. | MongoDB cursor | Keep the original filter, order and capacity refusal.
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
            if layer2_core::sandbox::agent_io::queued_cancellation_eligible(&record)
                && layer2_core::sandbox::agent_io::queued_input_editable_actor(&record)
            {
                result.push(record);
            }
            if result.len() > layer2_core::sandbox::agent_io::MAX_COMMAND_QUEUE_CAPACITY as usize {
                return Err(CommandLedgerError::Corrupt);
            }
        }
        Ok(result)
    }

    // formal: blocked — Build the existing lane subset update for a caller-owned bulk write. | BSON driver | Keep the lane key and encoded fields.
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

    // formal: blocked — Build the existing command revision update for a caller-owned bulk write. | BSON driver | Keep the history marker and revision predicates.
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

    // formal: blocked — Apply only the lane write on the existing client session. | MongoDB | Keep the one-match requirement.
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
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Apply only the command write on the existing client session. | MongoDB | Keep revision and history predicates and the one-match requirement.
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
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Stage the existing interruption record in the caller's transaction. | MongoDB | Preserve the unfinished-state, revision and history filters.
    pub async fn interrupt_command_in_session(
        &self,
        command: &mut AdmittedAgentCommand,
        evidence: &Document,
        tx: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let revision = signed(command.revision, "command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        command.revision = command
            .revision
            .checked_add(1)
            .ok_or(CommandLedgerError::Corrupt)?;
        command.status = AgentResponseStatus::Cancelled;
        command.work.lease = None;
        command.work.failure = None;
        let mut fields = records::document(command)?;
        fields.remove("_id");
        records::set_status(&mut fields, records::INTERRUPTED)?;
        fields.insert("interruption", evidence.clone());
        let result = self.command_rows()
            .update_one(
                doc! {
                    "_id": command.receipt.envelope.command_id.as_str(),
                    "revision": revision,
                    "status": { "$in": records::UNFINISHED },
                    "channel_history_seal": { "$exists": false },
                },
                doc! { "$set": fields, "$unset": { "model_budget_failure": "", "admission_capacity_failure": "" } },
            )
            .session(&mut *tx)
            .await?;
        if result.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Fence the exact source command in the caller's transaction. | MongoDB | Keep its schema/revision filter and single increment.
    pub async fn fence_queued_cancellation_source_in_session(
        &self,
        response: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<(), ApplyError> {
        let revision = signed(response.revision, "source command revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let changed = self.command_rows().update_one(doc! {"_id": response.receipt.envelope.command_id.as_str(), "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": revision}, doc! {"$inc": {"queued_cancellation_fence": 1_i64}}).session(session).await?;
        if changed.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
        Ok(())
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade.
    pub async fn admitted_command_row(
        &self,
        scope: &str,
        key_sha256: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "scope": scope, "key_sha256": key_sha256 })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade.
    pub async fn external_event_command_row(
        &self,
        key: &str,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "external_event_key": key })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade.
    pub async fn response_command_row(
        &self,
        id: &layer2_core::ids::AgentResponseId,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "response_id": id.as_str() })
            .await
    }

    // formal: blocked — Read one command with its existing key predicate. | MongoDB | Preserve driver errors for the facade.
    pub async fn command_row(
        &self,
        id: &AgentCommandId,
    ) -> mongodb::error::Result<Option<Document>> {
        self.command_rows()
            .find_one(doc! { "_id": id.as_str() })
            .await
    }

    // formal: blocked — Read at most two commands for a dispatch operation. | MongoDB cursor | Preserve overflow, ambiguity and driver refusals.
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
        if cursor
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
        Ok(first)
    }

    // formal: blocked — Observe terminal readback at the prior operation time on the same client. | MongoDB | Keep majority, primary, deadline and exact receipt checks.
    pub async fn terminal_command_readback_in_session(
        &self,
        expected: &AdmittedAgentCommand,
        session: &mut ClientSession,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        let row = self
            .command_rows()
            .find_one(doc! { "_id": expected.receipt.envelope.command_id.as_str() })
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .max_time(READBACK_BUDGET)
            .session(session)
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?;
        let command = row.as_ref().map(records::read).transpose()?;
        Ok(command.filter(|command| {
            command.status.is_terminal()
                && command.revision >= expected.revision
                && command.receipt == expected.receipt
                && command.work.dispatch == expected.work.dispatch
        }))
    }
}
