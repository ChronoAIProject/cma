//! Retained BSON envelopes for resource execution records.

use bson::{doc, Document};
use cma_runtime_wire::resource_execution_protocol::Generation;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    revocations::{ExecutionError, ExecutionResult},
    rules::{
        execution_envelope_tag, execution_record_size, ExecutionRecordMode,
        EXECUTION_RECORD_PROTOCOL,
    },
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_records_spec.rs");

/// A verified never-activated store is distinct from a missing activation latch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(tag = "state", rename_all = "snake_case", deny_unknown_fields))]
pub enum ActivationStateV1 {
    NeverActivated,
    Activated { epoch: Generation },
}

/// The outcome of comparing the actual BSON receipt to the retained latch.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActivationReceipt {
    Missing,
    Matching,
    Mismatched,
}

// Rule — A missing latch authorizes no fallback when a receipt remains.
// An activated latch must retain its own matching receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures activation_records_result(latch, receipt, out)))]
pub fn activation_records(
    latch: Option<ActivationStateV1>,
    receipt: ActivationReceipt,
) -> ExecutionResult<Option<ActivationStateV1>> {
    match (&latch, receipt) {
        (None | Some(ActivationStateV1::NeverActivated), ActivationReceipt::Missing)
        | (Some(ActivationStateV1::Activated { .. }), ActivationReceipt::Matching) => Ok(latch),
        _ => Err(ExecutionError::Corrupt),
    }
}

/// Encode a retained execution payload with its schema tag.
// formal: blocked — Encode the supplied payload and envelope. | Serde JSON and BSON | Serde encodes the exact payload bytes and bson::doc! writes the fixed envelope. execution_record_size proves the Capacity refusal. | execution_records::retained_envelopes_preserve_wire_values_and_bounds
pub fn encode<T: Serialize>(id: &str, record: &T) -> ExecutionResult<Document> {
    let value = serde_json::to_string(record).map_err(|_| ExecutionError::Corrupt)?;
    execution_record_size(ExecutionRecordMode::Write, value.len())?;
    Ok(doc! {"_id":id,"protocol":EXECUTION_RECORD_PROTOCOL,"record":value})
}

/// Read the supported envelope before decoding its bounded JSON payload.
// formal: blocked — Read the versioned execution payload. | BSON and Serde JSON | BSON decodes the integer and string types, and Serde decodes the retained JSON. execution_envelope_tag and execution_record_size prove the exact tag and length refusals. | execution_records::retained_envelopes_preserve_wire_values_and_bounds
pub fn decode<T: DeserializeOwned>(document: &Document) -> ExecutionResult<T> {
    execution_envelope_tag(document.get_i32("protocol").ok())?;
    let text = document
        .get_str("record")
        .map_err(|_| ExecutionError::Corrupt)?;
    execution_record_size(ExecutionRecordMode::Read, text.len())?;
    serde_json::from_str(text).map_err(|_| ExecutionError::Corrupt)
}

/// Project the replacement payload as a field update.
// formal: no decision — Remove the row identity and wrap the remaining supplied fields in the fixed BSON setter.
pub fn update_record(mut next: Document) -> Document {
    // The protocol writer owns the payload fields. Erasure attribution belongs
    // to the original admission and must survive subsequent state transitions.
    next.remove("_id");
    doc! {"$set":next}
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ActivationStateV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ActivationStateV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
