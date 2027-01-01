//! Bound metadata reads used before decoding a legacy Agent log row.
use super::{invalid, rules::metadata_schema_matches};
use crate::{agent_commands::records::integer, agent_log_reader_rules::inactivity_row_size};
use cma_kit_mongo::integer::unsigned_value;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::Document;

// formal: core — Read an Int32 or Int64 sequence and convert the observed signed value. | MongoDB BSON | Read the original integer variant, then apply cma_kit_mongo::integer::unsigned_value. | agent_commands::command_row_rules::command_integer
pub fn sequence(row: &Document) -> Option<u64> {
    unsigned_value(scalar_integer(row, "seq")?)
}

// formal: core — Qualify the stored version before applying the bound to a BSON Int64 size. | MongoDB BSON | Refuse the envelope first, then pass the original Int64 size to the shared row bound. | agent_log_storage::inactivity::rules::metadata_schema_matches
pub fn row_bytes(row: &Document, maximum: usize) -> Result<usize, SandboxStoreError> {
    // Oversized rows may never reach the full decoder. Refuse unsupported
    // envelopes before their projected sizes can decide the proof outcome.
    if !metadata_schema_matches(scalar_integer(row, "document_schema_version")) {
        return Err(invalid());
    }
    row.get_i64("bytes")
        .ok()
        .and_then(|value| inactivity_row_size(value, maximum))
        .ok_or_else(invalid)
}

// formal: core — Read a stored integer in either original BSON width. | MongoDB BSON | Return no value for an absent field or another BSON type. | agent_commands::command_row_rules::command_integer
pub(super) fn scalar_integer(row: &Document, key: &str) -> Option<i64> {
    integer(row.get(key)?)
}
