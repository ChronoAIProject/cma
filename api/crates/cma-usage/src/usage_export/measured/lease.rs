//! Measured-worker lease custody and exact MongoDB claim and fence records.

use super::{keys, records::MeasuredStream, MeasuredFormatError};
use crate::usage_export::{
    measured_lease_rules::{measured_claim_plan, measured_lease_clock, ClaimHolder},
    records::encode,
};
use mongodb::bson::{doc, DateTime, Document};

pub use crate::usage_export::measured_lease_rules::{
    measured_lease_fenced, measured_lease_scope, measured_lease_seconds,
};

// formal: no decision — Encode scalar BSON field type predicates as a fixed ordered list.
fn lease_shape() -> [Document; 3] {
    [
        doc! {"$eq":[{"$type":"$lease_holder"},"string"]},
        doc! {"$in":[{"$type":"$lease_generation"},["int","long"]]},
        doc! {"$eq":[{"$type":"$lease_until"},"date"]},
    ]
}

// formal: core — BSON carries the measured_lease_clock deadline predicate after the scalar type predicates. | measured_usage::measured_lease_preserves_exact_claim_and_fence
fn lease_predicates(claim: bool) -> Vec<Document> {
    let mut predicates = lease_shape().to_vec();
    predicates.push(doc! {(measured_lease_clock(claim)):["$lease_until","$$NOW"]});
    predicates
}

// formal: core — BSON encodes the generation interval, step, holder and duration from measured_claim_plan and the inclusive expiry from measured_lease_clock. | measured_usage::measured_lease_preserves_exact_claim_and_fence
pub fn claim_write(key: &str, member: Option<&str>) -> (Document, Vec<Document>) {
    let plan = measured_claim_plan(member);
    let next = doc! {"$add":["$lease_generation",plan.generation_step]};
    let holder = match plan.holder {
        ClaimHolder::Member(member) => doc! {"$literal":member},
        ClaimHolder::NextGeneration => doc! {"$toString":&next},
    };
    (
        doc! {
            "_id":keys::id(key),
            "lease_generation":{"$gte":plan.generation_min,"$lt":plan.generation_end},
            "$expr":{"$and":lease_predicates(true)},
        },
        vec![doc! {"$set":{
            "lease_holder":holder,"lease_generation":next,
            "lease_started_at":"$$NOW","lease_until":{"$add":["$$NOW",plan.duration_ms]},
        }}],
    )
}

// formal: core — Encode the exact stream, holder and generation with scalar predicates and the strict measured_lease_clock deadline. | measured_usage::measured_lease_preserves_exact_claim_and_fence
pub fn active_filter(stream: &MeasuredStream, holder: &str, generation: i64) -> Document {
    doc! {
        "_id":keys::id(&stream.key()),
        "lease_holder":holder,
        "lease_generation":generation,
        "$expr":{"$and":lease_predicates(false)},
    }
}

// formal: no decision — Encode the fixed epoch deadline to release the current lease.
pub fn release_write() -> Document {
    doc! {"$set":{"lease_until":DateTime::from_millis(0)}}
}

// formal: core — BSON encodes the retained stream in the exact active_filter and its fixed fence increment. | measured_usage::measured_lease_preserves_exact_claim_and_fence
pub fn fence_write(
    stream: &MeasuredStream,
    holder: &str,
    generation: i64,
) -> Result<(Document, Document), MeasuredFormatError> {
    let mut filter = active_filter(stream, holder, generation);
    filter.insert("record", encode(stream)?);
    Ok((filter, doc! {"$inc":{"publication_fence":1_i64}}))
}
