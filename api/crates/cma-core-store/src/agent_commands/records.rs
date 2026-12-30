//! BSON representation of a durable Agent command and its compatible sidecars.
use cma_kit_mongo::{read_record, record_bson, signed};
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::bson::{doc, Bson, Document};

use crate::DOCUMENT_SCHEMA_VERSION;

pub const ADMITTED: &str = "admitted";
pub const PENDING_STARTUP: &str = "pending_startup";
pub const INTERRUPTED: &str = "interrupted";
pub const RUNNING: &str = "running";
pub const LEGACY_RUNNING: &str = "in_progress";
pub const WAITING_ACTION: &str = "waiting_action";
pub const UNFINISHED: [&str; 6] = [
    ADMITTED,
    PENDING_STARTUP,
    "queued",
    RUNNING,
    LEGACY_RUNNING,
    WAITING_ACTION,
];

pub fn dispatched_status_filter() -> Document {
    doc! { "$in": [RUNNING, LEGACY_RUNNING, WAITING_ACTION] }
}

pub fn work_scan_status_filter() -> Document {
    doc! { "$in": ["queued", RUNNING, LEGACY_RUNNING, WAITING_ACTION] }
}

pub fn claimable_status_filter() -> Document {
    // Legacy waiting rows still require the command-level eligibility check.
    doc! { "$in": ["queued", WAITING_ACTION] }
}

pub fn integer(value: &Bson) -> Option<i64> {
    match value {
        Bson::Int32(value) => Some(i64::from(*value)),
        Bson::Int64(value) => Some(*value),
        _ => None,
    }
}

pub fn document(record: &AdmittedAgentCommand) -> Result<Document, CommandLedgerError> {
    record.validate()?;
    let envelope = &record.receipt.envelope;
    let mut compatible = record.clone();
    let budget_failure = compatible.work.failure.as_mut().and_then(|failure| {
        failure.code.budget_error().inspect(|_| {
            failure.code = failure.code.legacy_code();
        })
    });
    let capacity_failure = compatible.work.failure.as_mut().is_some_and(|failure| {
        if failure.code
            == layer2_core::sandbox::agent_io::CommandFailureCode::SessionCapacityUnavailable
        {
            failure.code = failure.code.legacy_code();
            true
        } else {
            false
        }
    });
    let mut document = doc! {
        "_id": envelope.command_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "agent_id": envelope.agent_id.as_str(),
        "scope": record.scope(),
        "key_sha256": &record.key_sha256,
        "agent_order": signed(record.receipt.agent_order, "command order").map_err(|_| CommandLedgerError::Corrupt)?,
        "response_id": record.receipt.response_id.as_ref().map(|id| id.as_str()),
        "status": record_bson(&record.status).map_err(|_| CommandLedgerError::Corrupt)?,
        "queue_deadline": &record.queue_deadline,
        "revision": signed(record.revision, "command revision").map_err(|_| CommandLedgerError::Corrupt)?,
        "record": record_bson(&compatible).map_err(|_| CommandLedgerError::Corrupt)?,
    };
    if let Some(reason) = budget_failure {
        document.insert(
            "model_budget_failure",
            record_bson(&reason).map_err(|_| CommandLedgerError::Corrupt)?,
        );
    }
    if capacity_failure {
        document.insert("admission_capacity_failure", "session_capacity_unavailable");
    }
    if let Some(input) = &record.queued_input {
        document.insert(
            "queued_input",
            record_bson(input).map_err(|_| CommandLedgerError::Corrupt)?,
        );
    }
    if let Some(key) = envelope.external_event_key() {
        document.insert("external_event_key", key);
    }
    // Older binaries reject this strict-record marker before claiming the
    // command. Ignoring the additive sidecar must never dispatch original text.
    if guarded_input(record) {
        document
            .get_document_mut("record")
            .map_err(|_| CommandLedgerError::Corrupt)?
            .insert("queued_input_required", 1_i32);
    }
    Ok(document)
}

pub fn read(value: &Document) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let mut retained = value.clone();
    let nested = retained
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let status = value
        .get_str("status")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    if nested.get_str("status").ok() != Some(status) {
        return Err(CommandLedgerError::Corrupt);
    }
    let projected = match status {
        ADMITTED | PENDING_STARTUP => "queued",
        RUNNING => LEGACY_RUNNING,
        INTERRUPTED => "cancelled",
        other => other,
    };
    nested.insert("status", projected);
    let marker = nested.remove("queued_input_required");
    let mut record: AdmittedAgentCommand =
        read_record(&retained, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    if status == INTERRUPTED {
        let interruption = value
            .get_document("interruption")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if interruption
            .get_i64("op_fence")
            .ok()
            .is_none_or(|fence| fence < 1)
            || interruption
                .get_i64("event_cursor")
                .ok()
                .and_then(|cursor| u64::try_from(cursor).ok())
                .is_none_or(|cursor| cursor < record.receipt.event_cursor)
            || interruption
                .get_str("at")
                .ok()
                .and_then(layer2_core::seconds_from_rfc3339)
                .is_none()
            || record.work.failure.is_some()
        {
            return Err(CommandLedgerError::Corrupt);
        }
    }
    record.queued_input = value
        .get("queued_input")
        .map(|input| {
            mongodb::bson::deserialize_from_bson(input.clone())
                .map_err(|_| CommandLedgerError::Corrupt)
        })
        .transpose()?;
    if marker != guarded_input(&record).then_some(mongodb::bson::Bson::Int32(1)) {
        return Err(CommandLedgerError::Corrupt);
    }
    if let Some(value) = value.get("model_budget_failure") {
        use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
        let reason: layer2_core::budget::BudgetError =
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)?;
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if record.status != AgentResponseStatus::Failed
            || record.work.dispatch.is_some()
            || failure.code != CommandFailureCode::ExecutionFailed
        {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::from_budget(reason);
    }
    if let Some(value) = value.get("admission_capacity_failure") {
        use layer2_core::sandbox::agent_io::{AgentResponseStatus, CommandFailureCode};
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if value.as_str() != Some("session_capacity_unavailable")
            || record.status != AgentResponseStatus::Failed
            || record.work.dispatch.is_some()
            || failure.code != CommandFailureCode::ExecutionFailed
        {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::SessionCapacityUnavailable;
    }
    let expected = document(&record)?;
    if value.get("external_event_key") != expected.get("external_event_key")
        || expected.iter().any(|(key, field)| match key.as_str() {
            "record" => false,
            "status" => field.as_str() != Some(projected),
            _ => value.get(key) != Some(field),
        })
    {
        return Err(CommandLedgerError::Corrupt);
    }
    Ok(record)
}

fn guarded_input(record: &AdmittedAgentCommand) -> bool {
    record.queued_input.is_some() && !record.status.is_terminal() && record.work.dispatch.is_none()
}

pub fn set_status(document: &mut Document, status: &str) -> Result<(), CommandLedgerError> {
    document.insert("status", status);
    document
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?
        .insert("status", status);
    Ok(())
}
