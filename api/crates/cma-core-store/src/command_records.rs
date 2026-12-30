//! Stored command BSON and its compatibility projections.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::bson::{doc, Bson, Document};

mod rules;

pub use rules::{ADMITTED, INTERRUPTED, LEGACY_RUNNING, PENDING_STARTUP, RUNNING, WAITING_ACTION};

#[cfg(verus_keep_ghost)]
include!("command_records/client_exports_spec.rs");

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
    crate::command_reconcile_heads::bson_integer(Some(value))
}

// formal: core — Compare the BSON envelope status and return its historical stored representation. | command_records::rules::stored_status
pub fn normalized_status<'a>(
    status: &'a str,
    nested: &Document,
) -> Result<&'a str, CommandLedgerError> {
    rules::stored_status(status, nested.get_str("status").ok()).ok_or(CommandLedgerError::Corrupt)
}

// formal: core — Convert the BSON interruption data before checking its fence, cursor and timestamp. | command_records::rules::valid_interruption
pub fn interruption_matches(
    interruption: &Document,
    admitted_cursor: u64,
    has_failure: bool,
) -> bool {
    rules::valid_interruption(
        interruption.get_i64("op_fence").ok(),
        interruption.get_i64("event_cursor").ok(),
        admitted_cursor,
        interruption
            .get_str("at")
            .ok()
            .and_then(layer2_core::seconds_from_rfc3339)
            .is_some(),
        has_failure,
    )
}

// formal: core — Match the exact retained BSON marker implied by the command's dispatch state. | command_records::rules::guard_input
pub fn queued_input_marker_matches(
    marker: Option<&Bson>,
    has_input: bool,
    terminal: bool,
    dispatched: bool,
) -> bool {
    let expected = rules::guard_input(has_input, terminal, dispatched).then_some(Bson::Int32(1));
    marker == expected.as_ref()
}

// formal: core — Validate the capacity sidecar tag at the BSON boundary. | command_records::rules::valid_failure_sidecar
pub fn capacity_sidecar_matches(
    value: &Bson,
    failed: bool,
    dispatched: bool,
    legacy_failure: bool,
) -> bool {
    rules::valid_failure_sidecar(
        failed,
        dispatched,
        legacy_failure,
        value.as_str() == Some("session_capacity_unavailable"),
    )
}

// formal: core — Serialize and write the original guarded-input marker. | command_records::rules::guard_input
pub fn document(
    record: &AdmittedAgentCommand,
    schema_version: i64,
) -> Result<Document, CommandLedgerError> {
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
        "document_schema_version": schema_version,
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

pub fn read(
    value: &Document,
    schema_version: i64,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let mut retained = value.clone();
    let nested = retained
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let status = value
        .get_str("status")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let projected = normalized_status(status, nested)?;
    nested.insert("status", projected);
    let marker = nested.remove("queued_input_required");
    if crate::command_reconcile_heads::bson_integer(retained.get("document_schema_version"))
        != Some(schema_version)
    {
        return Err(CommandLedgerError::Corrupt);
    }
    let encoded = retained
        .get("record")
        .cloned()
        .ok_or(CommandLedgerError::Corrupt)?;
    let mut record: AdmittedAgentCommand =
        mongodb::bson::deserialize_from_bson(encoded).map_err(|_| CommandLedgerError::Corrupt)?;
    if status == INTERRUPTED {
        let interruption = value
            .get_document("interruption")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if !interruption_matches(
            interruption,
            record.receipt.event_cursor,
            record.work.failure.is_some(),
        ) {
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
    if !queued_input_marker_matches(
        marker.as_ref(),
        record.queued_input.is_some(),
        record.status.is_terminal(),
        record.work.dispatch.is_some(),
    ) {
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
        if !rules::valid_failure_sidecar(
            record.status == AgentResponseStatus::Failed,
            record.work.dispatch.is_some(),
            failure.code == CommandFailureCode::ExecutionFailed,
            true,
        ) {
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
        if !capacity_sidecar_matches(
            value,
            record.status == AgentResponseStatus::Failed,
            record.work.dispatch.is_some(),
            failure.code == CommandFailureCode::ExecutionFailed,
        ) {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::SessionCapacityUnavailable;
    }
    let expected = document(&record, schema_version)?;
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
    rules::guard_input(
        record.queued_input.is_some(),
        record.status.is_terminal(),
        record.work.dispatch.is_some(),
    )
}

pub fn set_status(document: &mut Document, status: &str) -> Result<(), CommandLedgerError> {
    document.insert("status", status);
    document
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?
        .insert("status", status);
    Ok(())
}
