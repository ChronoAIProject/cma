//! BSON representation of a durable Agent command and its compatible sidecars.
use cma_kit_mongo::{read_record, record_bson, signed};
use layer2_core::sandbox::agent_io::{
    AdmittedAgentCommand, AgentResponseStatus, CommandFailureCode, CommandLedgerError,
};
use mongodb::bson::{doc, Bson, Document};

use crate::DOCUMENT_SCHEMA_VERSION;

use super::command_row_rules::{
    claimable_statuses, command_exact_mirror_matches, command_failure_restore_allowed,
    command_failure_sidecar, command_guarded_input, command_integer, command_interruption_matches,
    command_mirror, command_queued_marker_matches, command_queued_marker_value,
    command_status_mirror_matches, command_status_projection, command_status_writes,
    dispatched_statuses, runnable_statuses, CommandFailureKind, CommandFailureSidecar,
    CommandInteger, CommandMirror, CommandStatusWrite, QueuedMarker, StoredFailureSidecar,
};

pub use super::command_row_rules::{
    ADMITTED, INTERRUPTED, LEGACY_RUNNING, PENDING_STARTUP, RUNNING, WAITING_ACTION,
};
pub const UNFINISHED: [&str; 6] = [
    ADMITTED,
    PENDING_STARTUP,
    "queued",
    RUNNING,
    LEGACY_RUNNING,
    WAITING_ACTION,
];

// formal: core — Select the dispatched commands. | BSON | Match the stored status against the list of the rule. | agent_commands::command_row_rules::dispatched_statuses
pub fn dispatched_status_filter() -> Document {
    doc! { "$in": dispatched_statuses() }
}

// formal: core — Select the commands that work discovery reads. | BSON | Match the stored status against the list of the rule. | agent_commands::command_row_rules::runnable_statuses
pub fn work_scan_status_filter() -> Document {
    doc! { "$in": runnable_statuses() }
}

// formal: core — Select the commands that a claim may start from. | BSON | Match the stored status against the list of the rule. | agent_commands::command_row_rules::claimable_statuses
pub fn claimable_status_filter() -> Document {
    // Legacy waiting rows still require the command-level eligibility check.
    doc! { "$in": claimable_statuses() }
}

// formal: core — Read a signed integer from either retained BSON integer width. | BSON | Project the original numeric variant. | agent_commands::command_row_rules::command_integer
pub fn integer(value: &Bson) -> Option<i64> {
    command_integer(match value {
        Bson::Int32(value) => CommandInteger::Int32(*value),
        Bson::Int64(value) => CommandInteger::Int64(*value),
        _ => CommandInteger::Other,
    })
}

// formal: core — Encode a validated command with its original compatibility sidecar. | BSON and AdmittedAgentCommand | Preserve the canonical status, signed mirrors, guarded input and retained failure encoding. | agent_commands::command_row_rules::command_failure_sidecar
pub fn document(record: &AdmittedAgentCommand) -> Result<Document, CommandLedgerError> {
    record.validate()?;
    let envelope = &record.receipt.envelope;
    let mut compatible = record.clone();
    let sidecar = match compatible.work.failure.as_mut() {
        None => CommandFailureSidecar::None,
        Some(failure) => {
            let kind = match failure.code {
                CommandFailureCode::SessionCapacityUnavailable => CommandFailureKind::Capacity,
                code => code
                    .budget_error()
                    .map_or(CommandFailureKind::Other, CommandFailureKind::Budget),
            };
            let sidecar = command_failure_sidecar(kind);
            if !matches!(&sidecar, CommandFailureSidecar::None) {
                failure.code = failure.code.legacy_code();
            }
            sidecar
        }
    };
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
    match sidecar {
        CommandFailureSidecar::Budget(reason) => {
            document.insert(
                "model_budget_failure",
                record_bson(&reason).map_err(|_| CommandLedgerError::Corrupt)?,
            );
        }
        CommandFailureSidecar::Capacity(label) => {
            document.insert("admission_capacity_failure", label);
        }
        CommandFailureSidecar::None => {}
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
    if let Some(marker) = command_queued_marker_value(guarded_input(record)) {
        document
            .get_document_mut("record")
            .map_err(|_| CommandLedgerError::Corrupt)?
            .insert("queued_input_required", marker);
    }
    Ok(document)
}

// formal: core — Validate stored status, interruption, guarded input, compatibility sidecars and exact mirrors. | BSON and AdmittedAgentCommand | Project original typed fields and retain the order of decode, restore and full mirror validation. | agent_commands::command_row_rules::command_status_projection
pub fn read(value: &Document) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let mut retained = value.clone();
    let nested = retained
        .get_document_mut("record")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let status = value
        .get_str("status")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let projected = command_status_projection(status, nested.get_str("status").ok())
        .ok_or(CommandLedgerError::Corrupt)?;
    nested.insert("status", projected);
    let marker = nested.remove("queued_input_required");
    let mut record: AdmittedAgentCommand =
        read_record(&retained, DOCUMENT_SCHEMA_VERSION).map_err(|_| CommandLedgerError::Corrupt)?;
    if status == INTERRUPTED {
        let interruption = value
            .get_document("interruption")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        if !command_interruption_matches(
            interruption.get_i64("op_fence").ok(),
            interruption.get_i64("event_cursor").ok(),
            record.receipt.event_cursor,
            interruption
                .get_str("at")
                .ok()
                .and_then(layer2_core::seconds_from_rfc3339)
                .is_some(),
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
    let marker = match marker {
        None => QueuedMarker::Missing,
        Some(Bson::Int32(value)) => QueuedMarker::Present(CommandInteger::Int32(value)),
        Some(Bson::Int64(value)) => QueuedMarker::Present(CommandInteger::Int64(value)),
        Some(_) => QueuedMarker::Present(CommandInteger::Other),
    };
    if !command_queued_marker_matches(marker, guarded_input(&record)) {
        return Err(CommandLedgerError::Corrupt);
    }
    if let Some(value) = value.get("model_budget_failure") {
        let reason: layer2_core::budget::BudgetError =
            mongodb::bson::deserialize_from_bson(value.clone())
                .map_err(|_| CommandLedgerError::Corrupt)?;
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if !command_failure_restore_allowed(
            StoredFailureSidecar::Budget,
            record.status == AgentResponseStatus::Failed,
            record.work.dispatch.is_some(),
            failure.code == CommandFailureCode::ExecutionFailed,
        ) {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::from_budget(reason);
    }
    if let Some(value) = value.get("admission_capacity_failure") {
        let failure = record
            .work
            .failure
            .as_mut()
            .ok_or(CommandLedgerError::Corrupt)?;
        if !command_failure_restore_allowed(
            StoredFailureSidecar::Capacity(value.as_str()),
            record.status == AgentResponseStatus::Failed,
            record.work.dispatch.is_some(),
            failure.code == CommandFailureCode::ExecutionFailed,
        ) {
            return Err(CommandLedgerError::Corrupt);
        }
        failure.code = CommandFailureCode::SessionCapacityUnavailable;
    }
    let expected = document(&record)?;
    let equal = |left, right| left == right;
    if !command_exact_mirror_matches(
        expected.get("external_event_key"),
        value.get("external_event_key"),
        equal,
    ) {
        return Err(CommandLedgerError::Corrupt);
    }
    for (key, field) in expected.iter() {
        let matches = match command_mirror(key) {
            CommandMirror::Aggregate => true,
            CommandMirror::NormalizedStatus => {
                command_status_mirror_matches(field.as_str(), projected)
            }
            CommandMirror::Exact => {
                command_exact_mirror_matches(Some(field), value.get(key), equal)
            }
        };
        if !matches {
            return Err(CommandLedgerError::Corrupt);
        }
    }
    Ok(record)
}

// formal: core — Require the stored queued input guard only for undispatched nonterminal commands with input. | AdmittedAgentCommand | Project the original input, terminal status and dispatch presence. | agent_commands::command_row_rules::command_guarded_input
fn guarded_input(record: &AdmittedAgentCommand) -> bool {
    command_guarded_input(
        record.queued_input.is_some(),
        record.status.is_terminal(),
        record.work.dispatch.is_some(),
    )
}

// formal: core — Apply the original outer and nested status writes in order. | BSON Document | Preserve the outer write when the nested record is malformed. | agent_commands::command_row_rules::command_status_writes
pub fn set_status(document: &mut Document, status: &str) -> Result<(), CommandLedgerError> {
    for write in command_status_writes(status) {
        match write {
            CommandStatusWrite::Outer { field, status } => {
                document.insert(field, status);
            }
            CommandStatusWrite::Nested {
                record,
                field,
                status,
            } => {
                document
                    .get_document_mut(record)
                    .map_err(|_| CommandLedgerError::Corrupt)?
                    .insert(field, status);
            }
        }
    }
    Ok(())
}
