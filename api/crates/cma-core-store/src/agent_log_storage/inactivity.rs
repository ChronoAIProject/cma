//! Dormant legacy Agent log progress and bounded MongoDB source reads.

use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{
    bson::{doc, Bson, Document, RawDocumentBuf},
    options::Hint,
    ClientSession, Collection, SessionCursor,
};
use serde::{Deserialize, Serialize};

use super::{encode_tail_filter, INTEGRITY_HASH_BYTES, QUARANTINE_FIELD};

pub mod audit;
mod projection;
#[doc(hidden)]
pub mod rules;
mod tip;
pub use projection::{row_bytes, sequence};
use rules::ProgressRead;
pub use tip::{require_tip, validate as validate_tip};

pub const PROGRESS_FIELD: &str = "inactivity_log_proof_v1";

pub use audit::rules::AuditState as Preparation;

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
// formal: core — Refuse quarantine first and decode the original record. | BSON and Serde | Forward the stored inputs and decode only the selected value. | agent_log_storage::inactivity::rules::read_progress
pub fn decode_progress(row: &Document) -> Result<Option<Progress>, SandboxStoreError> {
    match rules::read_progress(row.contains_key(QUARANTINE_FIELD), row.get(PROGRESS_FIELD)) {
        ProgressRead::Quarantined => Err(invalid()),
        ProgressRead::Missing => Ok(None),
        ProgressRead::Decode(value) => mongodb::bson::deserialize_from_bson(value.clone())
            .map(Some)
            .map_err(|_| invalid()),
    }
}

/// Produce the existing value stored under the progress field.
// formal: blocked — Encode the existing fields with the original Serde representation. | BSON and Serde | Serde writes the fields. A value that it refuses is the fixed corruption error. | agent_log_strand_c::dormant_progress_preserves_bson_fields_and_refusals
pub fn encode_progress(progress: &Progress) -> Result<Document, SandboxStoreError> {
    mongodb::bson::serialize_to_document(progress).map_err(|_| invalid())
}

// formal: blocked — Return the fixed corruption error. | standard text | The error type holds an owned text. | agent_log_strand_c::dormant_progress_preserves_bson_fields_and_refusals
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("invalid legacy Agent inactivity proof".into())
}

/// Select only version metadata small enough for the tip and size reads.
// formal: core — Build the integer-only server projection. | BSON | Encode the selected source and type alternatives. | agent_log_storage::inactivity::rules::version
fn version_projection() -> Document {
    let plan = rules::version();
    let [int, long] = plan.integer_types;
    let fallback = match plan.fallback {
        rules::VersionFallback::Null => Bson::Null,
    };
    doc! { (plan.condition): [
        { (plan.in_types): [{ (plan.type_of): plan.source }, [int, long]] },
        plan.source,
        fallback,
    ] }
}

/// Read only the latest sequence and scalar version metadata.
// formal: core — Retain the qualified index and descending sequence order. | MongoDB driver | Encode the selected query. | agent_log_storage::inactivity::rules::tip
pub fn inactivity_tip<'a>(
    source: &'a Collection<Document>,
    agent_id: &str,
) -> mongodb::action::FindOne<'a, Document> {
    let plan = rules::tip(agent_id);
    let (identity, id) = plan.identity;
    let (sort, order) = plan.sort;
    let (omit, include_id) = plan.metadata.omit_id;
    let (seq, include_seq) = plan.metadata.sequence;
    source
        .find_one(doc! { identity: id })
        .hint(Hint::Name(plan.hint.into()))
        .sort(doc! { sort: order })
        .projection(doc! { omit: include_id, seq: include_seq, (plan.metadata.schema): version_projection() })
}

/// Measure the next 128 source rows before downloading any bodies.
// formal: core — Keep the exclusive lower bound, scalar observations and exact page cap. | MongoDB driver | Encode the selected stages in the existing session. | agent_log_storage::inactivity::rules::page_sizes
pub async fn inactivity_page_sizes(
    source: &Collection<Document>,
    agent_id: &str,
    after: Option<i64>,
    session: &mut ClientSession,
) -> mongodb::error::Result<SessionCursor<Document>> {
    let plan = rules::page_sizes(agent_id, after);
    let [matching, sorting, limit, projection] = plan.stages;
    let (sort, order) = plan.sort;
    let (omit, include_id) = plan.metadata.omit_id;
    let (seq, include_seq) = plan.metadata.sequence;
    let (identity, agent_id) = plan.filter.identity;
    let mut filter = doc! { identity: agent_id };
    if let Some((field, comparison, head)) = plan.filter.sequence {
        filter.insert(field, doc! { comparison: head });
    }
    source
        .aggregate([
            doc! { matching: filter },
            doc! { sorting: { sort: order } },
            doc! { limit: plan.limit },
            doc! { projection: {
                omit: include_id, seq: include_seq, (plan.metadata.schema): version_projection(),
                (plan.bytes.field): encode_size(),
            } },
        ])
        .hint(Hint::Name(plan.hint.into()))
        .session(session)
        .await
}

/// Measure an exact source row with its owner, without loading the payload.
// formal: core — Preserve the original point filter and scalar projection. | MongoDB driver | Encode the selected stages in the existing session. | agent_log_storage::inactivity::rules::point_size
pub async fn inactivity_point_size(
    source: &Collection<Document>,
    row_id: &str,
    agent_id: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<SessionCursor<Document>> {
    let plan = rules::point_size(row_id, agent_id);
    let [matching, projection] = plan.stages;
    let (identity, id) = plan.identity;
    let (owner, agent) = plan.agent;
    let (omit, include_id) = plan.omit_id;
    source
        .aggregate([
            doc! { matching: { identity: id, owner: agent } },
            doc! { projection: { omit: include_id, (plan.schema): version_projection(),
                (plan.bytes.field): encode_size(),
            } },
        ])
        .session(session)
        .await
}

// formal: core — Let the server measure the whole stored row. | BSON | Write the measured size as a 64-bit number. | agent_log_storage::inactivity::rules::size_projection
fn encode_size() -> Document {
    let plan = rules::size_projection();
    doc! { (plan.long): { (plan.bson_size): plan.root } }
}

/// Read exactly the previously measured interval in the same transaction.
// formal: core — Use the inclusive source range and original sequence index and sort. | MongoDB driver | Encode the selected query. | agent_log_storage::inactivity::rules::page_rows
pub fn inactivity_page_rows<'a>(
    source: &'a Collection<RawDocumentBuf>,
    agent_id: &str,
    first: i64,
    last: i64,
) -> mongodb::action::Find<'a, RawDocumentBuf> {
    let plan = rules::page_rows(agent_id, first, last);
    let sequence = plan.filter.sequence;
    source
        .find(encode_tail_filter(plan.filter))
        .hint(Hint::Name(plan.hint.into()))
        .sort(doc! { sequence: plan.sort })
}
