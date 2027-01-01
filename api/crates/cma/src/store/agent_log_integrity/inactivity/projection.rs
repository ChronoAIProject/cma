//! Bound metadata reads used before decoding a legacy Agent log row.
use super::{invalid, MAX_AGENT_LOG_DOCUMENT_BYTES};
use crate::store::sandbox_mongo::require_version;
use cma_core_store::agent_log_reader_rules::inactivity_row_size;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{Bson, Document};

pub(super) fn sequence(row: &Document) -> Option<u64> {
    match row.get("seq")? {
        Bson::Int32(value) => u64::try_from(*value).ok(),
        Bson::Int64(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}

pub(super) fn row_bytes(row: &Document) -> Result<usize, SandboxStoreError> {
    // Oversized rows may never reach the full decoder. Refuse unsupported
    // envelopes before their projected sizes can decide the proof outcome.
    require_version(row).map_err(|_| invalid())?;
    row.get_i64("bytes")
        .ok()
        .and_then(|value| inactivity_row_size(value, MAX_AGENT_LOG_DOCUMENT_BYTES))
        .ok_or_else(invalid)
}
