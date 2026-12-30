//! Exact report retirement writes and bounded cleanup receipts.

use super::{unavailable, Result};
use crate::report_retirement_rules::{report_retired_state, report_sweep_receipt};
use crate::usage_export::completeness_rules::retained_text_matches;
use mongodb::bson::{doc, Bson, Document};

pub use crate::report_retirement_rules::{
    report_retirement_fenced, report_sweep_batch, report_sweep_order, ChildFamily, SweepBatch,
};

pub const VIEW_KIND: &str = "retained_view_v1";
pub const GENERATION_FIELD: &str = "projection_generation";

// formal: no decision — Convert the MongoDB server clock expression to whole seconds.
pub fn server_seconds() -> Document {
    doc! {"$toLong":{"$divide":[{"$toLong":"$$NOW"},1000_i64]}}
}

// Today's row must still match the candidate's generation and projection.
// formal: no decision — Carry typed driver getters and preserve raw BSON values, distinguishing absent fields from stored null.
pub fn retirement_fence(job: &Document) -> Result<Document> {
    Ok(doc! {
        "_id":job.get_str("_id").map_err(unavailable)?,
        "state":job.get_str("state").map_err(unavailable)?,
        "reserved":true,
        "generation":job.get_i64("generation").map_err(unavailable)?,
        "kind":job.get("kind").cloned().unwrap_or_else(|| doc! {"$exists":false}.into()),
        GENERATION_FIELD:job.get(GENERATION_FIELD).cloned().unwrap_or_else(|| doc! {"$exists":false}.into()),
    })
}

// formal: core — BSON supplies the kind to report_retired_state, which selects the exact state. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
pub fn retired_state(job: &Document) -> &'static str {
    report_retired_state(retained_text_matches(job.get_str("kind").ok(), VIEW_KIND))
}

// formal: core — BSON carries the candidate fence and server-time expiry. report_retired_state selects the terminal state. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
pub fn retirement_write(job: &Document) -> Result<(Document, Vec<Document>)> {
    let mut filter = retirement_fence(job)?;
    filter.insert(
        "$expr",
        doc! {"$or":[
            {"$lte":["$logical_expires_at",server_seconds()]},
            {"$and":[{"$eq":["$kind",VIEW_KIND]},
                {"$lte":[{"$ifNull":["$retire_after",i64::MAX]},server_seconds()]}]},
        ]},
    );
    let update = vec![doc! {"$set":{
        "state":retired_state(job),"expires_at":Bson::Null,"cleanup_at":"$$NOW",
    }}];
    Ok((filter, update))
}

// formal: core — Read the MongoDB deletion receipt and apply the exact report_sweep_receipt rule. | report_retirement::retirement_keeps_exact_parent_and_delete_receipt
pub fn sweep_succeeded(reply: &Document, expected: i64) -> bool {
    report_sweep_receipt(
        reply
            .get_array("writeErrors")
            .is_ok_and(|errors| !errors.is_empty()),
        reply.contains_key("writeConcernError"),
        reply
            .get_i64("n")
            .or_else(|_| reply.get_i32("n").map(i64::from))
            .ok(),
        expected,
    )
}
