//! BSON filters and pipelines for report claims and live worker fences.

use super::retirement::{server_seconds, VIEW_KIND};
use crate::{
    report_work_lease_rules::{report_pressure_created_at, report_work_state},
    sandbox_metrics::{MetricsError, Result},
};
use mongodb::bson::{doc, Document};

pub use crate::report_work_lease_rules::{
    report_pressure_retry, report_work_deadline, PressureRetry, CLAIM_SECONDS,
};

// formal: core — BSON encodes the claimable states and report_work_state supplies both running tags. | report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
pub fn claim_filter(at: i64) -> Document {
    doc! {"logical_expires_at":{"$gt":at},"$or":[
        {"state":"pending"},
        {"state":report_work_state(false),"lease_until":{"$lte":at}},
        {"kind":VIEW_KIND,"state":"view_pending"},
        {"kind":VIEW_KIND,"state":report_work_state(true),"lease_until":{"$lte":at}},
    ]}
}

// formal: core — BSON applies report_work_state to each claim kind and carries the supplied holder and deadline. | report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
pub fn claim_update(holder: &str, expires_at: i64) -> Vec<Document> {
    vec![doc! {"$set":{
        "state":{"$cond":[{"$eq":["$kind",VIEW_KIND]},report_work_state(true),report_work_state(false)]},
        "lease_holder":holder,"lease_until":expires_at,"bytes":0_i64,
        "generation":{"$add":["$generation",1_i64]},
    }}]
}

// formal: core — BSON carries the exact lease identifiers, report_work_state and both strict server-time bounds. | report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
pub fn lease_fence(
    report_id: &str,
    generation: i64,
    holder: &str,
    retained_view: bool,
) -> Document {
    doc! {"_id":report_id,"generation":generation,"lease_holder":holder,
    "state":report_work_state(retained_view),
    "$expr":{"$and":[{"$gt":["$lease_until",server_seconds()]},
        {"$gt":["$logical_expires_at",server_seconds()]}]}}
}

// formal: core — Encode the earliest creation and minimum completion time beneath the live lease. report_pressure_created_at and report_work_deadline use separate samples. | report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
pub fn pressure_write(
    mut fence: Document,
    opened_at: u64,
    deadline_at: u64,
    retry: &PressureRetry,
) -> Result<(Document, Vec<Document>)> {
    let origin = report_pressure_created_at(opened_at, retry.started_within);
    let latest = report_work_deadline(deadline_at, retry.minimum_remaining)
        .ok_or(MetricsError::Unavailable)?;
    fence.insert("created_at", doc! {"$gte":origin as i64});
    fence.insert("logical_expires_at", doc! {"$gt":latest});
    let update = vec![doc! {"$set":{
        "lease_holder":"",
        "lease_until":{"$add":[server_seconds(),retry.wait_seconds]},
    }}];
    Ok((fence, update))
}
