//! Guarded storage update for deferring orphaned Workspace work.

use mongodb::bson::{doc, Bson, Document};
use mongodb::{error::Error, options::WriteConcern, Collection};

use super::orphan_rules::deferral_was_applied;

pub const ORPHAN_RECHECK_SECONDS: i64 = 30;

/// Mirrored fields observed before deciding whether to defer work.
pub struct DeferralObservation<'a> {
    pub id: &'a str,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub revision: i64,
    pub status: &'a Bson,
    pub ready_at: &'a str,
    pub work_lease_expiry: Option<&'a str>,
    pub operation: Option<&'a Document>,
}

// formal: blocked — Match the exact Workspace observation, due predicate and retained operation custody. | BSON | The BSON filter supplies both mirrors, the observed operation and the caller's schema and eligibility clauses. | workspace_worker_store::workspace_orphan_deferral_preserves_exact_filter_and_schedule
pub fn deferral_filter(
    observed: &DeferralObservation<'_>,
    schema_versions: Document,
    due_unleased: Document,
) -> Document {
    let lease_expiry = observed.work_lease_expiry.map_or(Bson::Null, Bson::from);
    let custody = match observed.operation {
        // An unadmitted observation must not defer custody acquired since its read.
        None => doc! {"op_lease": {"$exists": false}},
        // Admitted custody must still match the observation and Workspace status,
        // with an integer expiry that has passed by MongoDB time.
        Some(lease) => doc! {
            "op_lease": lease.clone(),
            "$expr": {"$and": [
                {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
                {"$lte": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                {"$or": [
                    {"$and": [
                        {"$eq": ["$status", "preparing"]},
                        {"$eq": ["$op_lease.op_kind", "create_workspace"]},
                    ]},
                    {"$and": [
                        {"$eq": ["$status", "removing"]},
                        {"$eq": ["$op_lease.op_kind", "remove_workspace"]},
                    ]},
                ]},
            ]},
        },
    };
    doc! {"$and": [
        {
            "_id": observed.id,
            "sandbox_id": observed.sandbox,
            "record.sandbox_id": observed.sandbox,
            "owner": observed.owner,
            "record.owner": observed.owner,
            "document_schema_version": schema_versions,
            "revision": observed.revision,
            "record.revision": observed.revision,
            "status": observed.status,
            "record.status": observed.status,
            "work_ready_at": observed.ready_at,
            "record.work.ready_at": observed.ready_at,
            "work_lease_expires_at": &lease_expiry,
            "record.work.lease.expires_at": lease_expiry,
            "channel_reuse_cleanup_execution": {"$exists": false},
            "owned_workspace_cleanup_admission_v1": {"$exists": false},
        },
        custody,
        due_unleased,
    ]}
}

// formal: blocked — Advance both revision mirrors and delay both ready timestamps by the MongoDB clock. | BSON | The update pipeline uses the same server-derived timestamp for both mirrors. | workspace_worker_store::workspace_orphan_deferral_preserves_exact_filter_and_schedule
pub fn deferral_update(next_revision: i64) -> Vec<Document> {
    let retry_at = doc! {"$dateToString": {
        "date": {"$dateAdd": {
            "startDate": "$$NOW",
            "unit": "second",
            "amount": ORPHAN_RECHECK_SECONDS,
        }},
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "timezone": "UTC",
    }};
    vec![doc! {"$set": {
        "work_ready_at": retry_at.clone(),
        "record.work.ready_at": retry_at,
        "revision": next_revision,
        "record.revision": next_revision,
    }}]
}

// formal: blocked — Apply the exact deferral with majority acknowledgement and report one modified row. | Awaited MongoDB driver | The driver applies the guarded filter and mirrored update. The count decision is proved by orphan_rules::deferral_was_applied. | workspace_worker_store::workspace_orphan_deferral_preserves_current_custody_in_mongo
pub async fn defer(
    workspaces: &Collection<Document>,
    observed: &DeferralObservation<'_>,
    schema_versions: Document,
    due_unleased: Document,
    next_revision: i64,
) -> Result<bool, Error> {
    let result = workspaces
        .update_one(
            deferral_filter(observed, schema_versions, due_unleased),
            deferral_update(next_revision),
        )
        .write_concern(WriteConcern::majority())
        .await?;
    Ok(deferral_was_applied(result.modified_count))
}
