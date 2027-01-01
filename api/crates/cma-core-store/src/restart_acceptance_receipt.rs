//! BSON codec for retained restart acceptance receipts.

use cma_types::OperationClaim;
use layer2_core::sandbox::store::{AgentControlStoreError, AgentRestartAcceptance};
use mongodb::bson::Document;

pub mod rules;

use rules::{receipt_header, replay_operation, Header, HistoricalSource, ReceiptKey, StoredKey};

/// Decode the original receipt and verify its operation against the caller's claim.
// formal: blocked — Validate the exact BSON envelope before checking the retained fingerprint. | BSON decoder and the operation name of the caller | Ask for the operation name only after the outcome was read. Decided by restart_acceptance_receipt::rules::receipt_header and restart_acceptance_receipt::rules::replay_operation. | restart_acceptance_receipt::receipt_refuses_bad_envelopes_before_reading_the_outcome
pub fn decode(
    claim: &OperationClaim,
    row: &Document,
    schema_version: i64,
    expected_operation: impl FnOnce() -> String,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    let stored = row.get_document("_id").ok().map(|key| StoredKey {
        count: key.len(),
        subject: key.get_str("subject").ok(),
        operation: key.get_str("operation").ok(),
        key: key.get_str("key").ok(),
    });
    match receipt_header(
        stored,
        row.get_i64("document_schema_version").ok(),
        row.get_binary_generic("fingerprint")
            .ok()
            .map(Vec::as_slice),
        ReceiptKey {
            subject: claim.subject().as_str(),
            operation: claim.operation(),
            key: claim.key(),
        },
        schema_version,
        claim.fingerprint().as_slice(),
    ) {
        Header::Corrupt => return Err(corrupt()),
        Header::Conflict => return Err(AgentControlStoreError::Conflict),
        Header::ReadOutcome => {}
    }
    let acceptance = decode_outcome(row.get_binary_generic("outcome").map_err(|_| corrupt())?)?;
    if !replay_operation(&acceptance.operation_id, &expected_operation()) {
        return Err(corrupt());
    }
    Ok(acceptance)
}

// formal: core — Serde decodes current and historical DTOs. Only the exact legacy source shape can replay without typed Stop authority. | restart_acceptance_receipt::rules::historical_source
fn decode_outcome(bytes: &[u8]) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    if let Ok(acceptance) = serde_json::from_slice::<AgentRestartAcceptance>(bytes) {
        if acceptance.source.is_some() {
            return Ok(acceptance);
        }
    }

    let mut outcome: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| corrupt())?;
    let source = outcome
        .as_object_mut()
        .and_then(|record| record.get_mut("source"))
        .ok_or_else(corrupt)?;
    let historical = source.as_object().ok_or_else(corrupt)?;
    let object = |field| {
        historical
            .get(field)
            .is_some_and(serde_json::Value::is_object)
    };
    let revision = |field| historical.get(field).and_then(serde_json::Value::as_u64);
    if !rules::historical_source(HistoricalSource {
        fields: historical.len(),
        conversation: historical
            .get("conversation_id")
            .and_then(serde_json::Value::as_str),
        runtime: object("runtime"),
        open: object("predecessor_open"),
        close: object("predecessor_close"),
        worktree: revision("worktree_revision"),
        workspace: revision("workspace_revision"),
        sandbox: revision("sandbox_revision"),
    }) {
        return Err(corrupt());
    }
    // The public acceptance can replay its original metadata. Historical
    // Open and Close DTOs supply no typed Stop authority for a new effect.
    *source = serde_json::Value::Null;
    serde_json::from_value(outcome).map_err(|_| corrupt())
}

// formal: blocked — Construct the fixed invalid receipt error. | Layer 2 store error | The error has one fixed text. | restart_acceptance_receipt::receipt_refuses_bad_envelopes_before_reading_the_outcome
fn corrupt() -> AgentControlStoreError {
    AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
}
