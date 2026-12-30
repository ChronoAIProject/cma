//! Dormant legacy Agent log progress and bounded MongoDB source reads.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document, RawDocumentBuf},
    options::Hint,
    ClientSession, Collection, SessionCursor,
};
use serde::{Deserialize, Serialize};

use super::{legacy_after_head_filter, INTEGRITY_HASH_BYTES, QUARANTINE_FIELD};

pub const PROGRESS_FIELD: &str = "inactivity_log_proof_v1";
const PAGE_ROWS: i64 = 128;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preparation {
    Pending,
    Certified,
    ByteLimit,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    pub revision: u64,
    pub head: u64,
    pub lineage: [u8; INTEGRITY_HASH_BYTES],
    pub through: u64,
    pub bytes: usize,
    pub tail_hash: [u8; INTEGRITY_HASH_BYTES],
    pub state: Preparation,
    pub integrity: Option<[u8; INTEGRITY_HASH_BYTES]>,
}

/// Read progress from the captured aggregate before using its source cursor.
// formal: blocked — Refuse quarantine first and decode the original record. | BSON and Serde | agent_log_strand_c::dormant_progress_preserves_bson_fields_and_refusals
pub fn decode_progress(row: &Document) -> Result<Option<Progress>, SandboxStoreError> {
    if row.contains_key(QUARANTINE_FIELD) {
        return Err(invalid());
    }
    row.get(PROGRESS_FIELD)
        .map(|value| mongodb::bson::deserialize_from_bson(value.clone()).map_err(|_| invalid()))
        .transpose()
}

/// Produce the existing value stored under the progress field.
// formal: blocked — Encode the existing fields with the original Serde representation. | BSON and Serde | agent_log_strand_c::dormant_progress_preserves_bson_fields_and_refusals
pub fn encode_progress(progress: &Progress) -> Result<Document, SandboxStoreError> {
    mongodb::bson::serialize_to_document(progress).map_err(|_| invalid())
}

// formal: no decision — Construct the existing corruption error without inspecting input.
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid legacy Agent inactivity proof".into())
}

/// Select only version metadata small enough for the tip and size reads.
// formal: blocked — Build the integer-only server projection. | BSON | projected_inactivity_log_reads_refuse_unsupported_rows
fn version_projection() -> Document {
    doc! { "$cond": [
        { "$in": [{ "$type": "$document_schema_version" }, ["int", "long"]] },
        "$document_schema_version",
        Bson::Null,
    ] }
}

/// Read only the latest sequence and scalar version metadata.
// formal: blocked — Retain the qualified index and descending sequence order. | MongoDB driver | projected_inactivity_log_reads_refuse_unsupported_rows
pub fn inactivity_tip<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
) -> mongodb::action::FindOne<'a, Document> {
    source
        .find_one(doc! { "agent_id": agent_id })
        .hint(Hint::Name("agent_log_sequence".into()))
        .sort(doc! { "seq": -1 })
        .projection(doc! { "_id": 0, "seq": 1, "document_schema_version": version_projection() })
}

/// Measure the next 128 source rows before downloading any bodies.
// formal: blocked — Keep the exclusive lower bound, scalar observations and exact page cap. | MongoDB driver | dormant_legacy_log_certifies_across_sweeps_and_preview_is_read_only
pub async fn inactivity_page_sizes(
    source: &Collection<Document>,
    agent_id: &str,
    after: Option<i64>,
    session: &mut ClientSession,
) -> mongodb::error::Result<SessionCursor<Document>> {
    source
        .aggregate([
            doc! { "$match": legacy_after_head_filter(agent_id, after) },
            doc! { "$sort": { "seq": 1 } },
            doc! { "$limit": PAGE_ROWS },
            doc! { "$project": { "_id": 0, "seq": 1, "document_schema_version": version_projection(),
            "bytes": { "$toLong": { "$bsonSize": "$$ROOT" } } } },
        ])
        .hint(Hint::Name("agent_log_sequence".into()))
        .session(session)
        .await
}

/// Measure an exact source row with its owner, without loading the payload.
// formal: blocked — Preserve the original point filter and scalar projection. | MongoDB driver | projected_inactivity_log_reads_refuse_unsupported_rows
pub async fn inactivity_point_size(
    source: &Collection<Document>,
    row_id: &str,
    agent_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<SessionCursor<Document>> {
    source
        .aggregate([
            doc! { "$match": { "_id": row_id, "agent_id": agent_id } },
            doc! { "$project": { "_id": 0, "document_schema_version": version_projection(),
            "bytes": { "$toLong": { "$bsonSize": "$$ROOT" } } } },
        ])
        .session(session)
        .await
}

/// Read exactly the previously measured interval in the same transaction.
// formal: blocked — Use the inclusive source range and original sequence index and sort. | MongoDB driver | dormant_legacy_certification_handles_adjacent_large_rows_and_reports_byte_limit
pub fn inactivity_page_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    first: i64,
    last: i64,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    source
        .find(doc! { "agent_id": agent_id, "seq": { "$gte": first, "$lte": last }})
        .hint(Hint::Name("agent_log_sequence".into()))
        .sort(doc! { "seq": 1 })
}
