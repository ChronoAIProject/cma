//! BSON codec for retained restart acceptance receipts.

use cma_types::OperationClaim;
use layer2_core::sandbox::store::{AgentControlStoreError, AgentRestartAcceptance};
use mongodb::bson::Document;

use crate::retained_agent_reads::{
    observed_restart_outcome, RestartOutcomeSource, RetainedRecordRead,
};
use crate::stored_value::{stored_value, StoredNull};

pub mod rules;

use rules::{receipt_header, replay_operation, Header, HistoricalSource, ReceiptKey, StoredKey};

/// Decode the original receipt and verify its operation against the caller's claim.
// formal: core — Check retained BSON, then decode the outcome and require the exact operation identity. | restart_acceptance_receipt::rules::receipt_header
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

// formal: core — Select the original receipt codec from the observed source before decoding the outcome. | JSON and AgentRestartAcceptance | A malformed current receipt refuses without reaching the historical decoder. | retained_agent_reads::observed_restart_outcome
fn decode_outcome(bytes: &[u8]) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    use serde_json::Value;

    let mut outcome: Value = serde_json::from_slice(bytes).map_err(|_| corrupt())?;
    let source = outcome.get("source");
    let observed = source.and_then(Value::as_object).map(|source| {
        let object = |field| source.get(field).is_some_and(Value::is_object);
        let revision = |field| source.get(field).and_then(Value::as_u64);
        RestartOutcomeSource {
            stop_present: source.contains_key("stop"),
            qualified_runtime_present: source.contains_key("qualified_runtime"),
            historical: HistoricalSource {
                fields: source.len(),
                conversation: source.get("conversation_id").and_then(Value::as_str),
                runtime: object("runtime"),
                open: object("predecessor_open"),
                close: object("predecessor_close"),
                worktree: revision("worktree_revision"),
                workspace: revision("workspace_revision"),
                sandbox: revision("sandbox_revision"),
            },
        }
    });
    match observed_restart_outcome(stored_value(
        source.is_some(),
        source.is_some_and(Value::is_null),
        StoredNull::IsMalformed,
        observed,
    )) {
        RetainedRecordRead::Current => serde_json::from_slice(bytes).map_err(|_| corrupt()),
        RetainedRecordRead::Historical => {
            // Historical Open and Close DTOs carry no typed Stop authority.
            outcome["source"] = Value::Null;
            serde_json::from_value(outcome).map_err(|_| corrupt())
        }
        RetainedRecordRead::Malformed => Err(corrupt()),
    }
}

// formal: no decision — Construct the fixed error for an invalid retained acceptance.
fn corrupt() -> AgentControlStoreError {
    AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
}
