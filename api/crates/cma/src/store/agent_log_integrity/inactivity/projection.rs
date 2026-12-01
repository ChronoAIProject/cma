//! Bound metadata reads used before decoding a legacy Agent log row.
use super::{invalid, MAX_AGENT_LOG_DOCUMENT_BYTES};
use crate::store::sandbox_mongo::require_version;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

pub(super) fn sequence(row: &Document) -> Option<u64> {
    match row.get("seq")? {
        Bson::Int32(value) => u64::try_from(*value).ok(),
        Bson::Int64(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}

pub(super) fn version_projection() -> Document {
    // A malformed version can itself be large. Keep the size and tip reads
    // bounded by returning only an integer or a value the decoder refuses.
    doc! { "$cond": [
        { "$in": [{ "$type": "$document_schema_version" }, ["int", "long"]] },
        "$document_schema_version",
        Bson::Null,
    ] }
}

pub(super) fn row_bytes(row: &Document) -> Result<usize, SandboxStoreError> {
    // Oversized rows may never reach the full decoder. Refuse unsupported
    // envelopes before their projected sizes can decide the proof outcome.
    require_version(row).map_err(|_| invalid())?;
    row.get_i64("bytes")
        .ok()
        .and_then(|value| usize::try_from(value).ok())
        .filter(|size| *size > 0 && *size <= MAX_AGENT_LOG_DOCUMENT_BYTES)
        .ok_or_else(invalid)
}
