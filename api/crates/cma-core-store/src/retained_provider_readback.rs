//! Majority readback of retained Sandbox provider evidence.

use mongodb::{
    bson::{doc, Bson, Document},
    options::ReadConcern,
    Collection,
};

pub mod rules;

use rules::{retained_provider_counters_match, StoredCounter};

/// Read the exact retained row with the caller's phase and deadline guards.
// formal: blocked — Apply the original ordered BSON conjunction and majority read concern. | BSON and MongoDB driver | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub async fn read_provider_row(
    sandboxes: &Collection<Document>,
    phase: Document,
    evidence: Document,
    deadline: Document,
) -> mongodb::error::Result<Option<Document>> {
    sandboxes
        .find_one(provider_filter(phase, evidence, deadline))
        .read_concern(ReadConcern::majority())
        .await
}

// formal: blocked — Encode the original ordered BSON terms. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub fn provider_filter(phase: Document, evidence: Document, deadline: Document) -> Document {
    doc! {"$and": [phase, evidence, deadline]}
}

/// Legacy absence is distinct from a present BSON null or a wrong BSON type.
// formal: blocked — Observe each BSON field once and pass its signed value or shape to the verified rule. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
pub fn provider_row_matches(
    row: &Document,
    expected_attempt: u32,
    expected_generation: u64,
) -> bool {
    retained_provider_counters_match(
        read_counter(row.get("op_attempt")),
        read_counter(row.get("runtime_generation")),
        expected_attempt,
        expected_generation,
    )
}

// formal: blocked — Observe the driver BSON variant and preserve its full signed value. | BSON | retained_provider_readback::retained_provider_readback_keeps_original_counter_shape
fn read_counter(value: Option<&Bson>) -> StoredCounter {
    match value {
        None => StoredCounter::Missing,
        Some(Bson::Int32(value)) => StoredCounter::Signed(i64::from(*value)),
        Some(Bson::Int64(value)) => StoredCounter::Signed(*value),
        Some(_) => StoredCounter::InvalidType,
    }
}
