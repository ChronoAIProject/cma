//! BSON codec for retained restart acceptance receipts.

use layer2_core::{
    sandbox::store::{AgentControlStoreError, AgentRestartAcceptance},
    OperationClaim,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Document};
use sha2::{Digest, Sha256};

pub mod rules;

use rules::{receipt_header, replay_operation, Header, HistoricalSource};

// formal: no decision — Carry the claim's subject, operation and key into their stored fields.
pub fn key(claim: &OperationClaim) -> Document {
    doc! {
        "subject": claim.subject().as_str(),
        "operation": claim.operation(),
        "key": claim.key(),
    }
}

// formal: blocked — sha2::Sha256 formats the original length-framed operation identity.
pub fn operation_id(claim: &OperationClaim) -> String {
    let mut hash = Sha256::new();
    hash.update(b"cma.agent.restart.operation.v1\0");
    for value in [claim.subject().as_str(), claim.operation(), claim.key()] {
        hash.update((value.len() as u64).to_be_bytes());
        hash.update(value.as_bytes());
    }
    format!("arst_{:x}", hash.finalize())
}

// formal: blocked — serde_json::to_vec and the BSON binary constructors encode the stored acceptance.
pub fn encode(
    claim: &OperationClaim,
    acceptance: &AgentRestartAcceptance,
    schema_version: i64,
) -> Result<Document, AgentControlStoreError> {
    let outcome = serde_json::to_vec(acceptance).map_err(|_| corrupt())?;
    Ok(doc! {
        "_id": key(claim),
        "document_schema_version": schema_version,
        "fingerprint": binary(claim.fingerprint().to_vec()),
        "outcome": binary(outcome),
    })
}

// formal: core — Check the retained envelope before decoding an outcome, then require its exact operation identity. | restart_acceptance_receipt::rules::receipt_header | restart_acceptance_receipt::rules::replay_operation
pub fn decode(
    claim: &OperationClaim,
    row: &Document,
    schema_version: i64,
) -> Result<AgentRestartAcceptance, AgentControlStoreError> {
    let fingerprint = row
        .get_binary_generic("fingerprint")
        .ok()
        .map(|stored| stored.as_slice() == claim.fingerprint());
    match receipt_header(
        row.get_document("_id").ok() == Some(&key(claim)),
        row.get_i64("document_schema_version").ok(),
        schema_version,
        fingerprint,
    ) {
        Header::Corrupt => return Err(corrupt()),
        Header::Conflict => return Err(AgentControlStoreError::Conflict),
        Header::ReadOutcome => {}
    }
    let acceptance = decode_outcome(row.get_binary_generic("outcome").map_err(|_| corrupt())?)?;
    if !replay_operation(&acceptance.operation_id, &operation_id(claim)) {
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
            .and_then(|value| value.as_str())
            .is_some_and(|value| !value.is_empty()),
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

// formal: no decision — Wrap the supplied bytes in the BSON generic binary subtype.
fn binary(bytes: Vec<u8>) -> Binary {
    Binary {
        subtype: BinarySubtype::Generic,
        bytes,
    }
}

// formal: no decision — Construct the fixed error for an invalid retained acceptance.
fn corrupt() -> AgentControlStoreError {
    AgentControlStoreError::Corrupt("stored Agent restart acceptance is invalid".into())
}
