//! Apply the exact numbered Workspace renewal in the caller's transaction.

use layer2_core::sandbox::{
    lifecycle::ActiveOpLease,
    store::{SandboxStoreError, WorkLeaseGrant},
    Workspace,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection,
};

use crate::{
    sandbox_storage::signed,
    work_lease_renewal::{rules::renewal_expiry_millis, RenewalError},
};

pub mod rules;
use rules::{claim_fence_fields, claim_labels, live_claim_fields};

// formal: core — Renew the exact numbered operation and ordinary claim in one collection write. | BSON and MongoDB session | Preserve the caller's guard, checked date, retained operation coordinates and exact driver errors. Also decided by workspace_numbered_renewal::rules::claim_fence_fields, workspace_numbered_renewal::rules::claim_labels, workspace_numbered_renewal::rules::live_claim_fields. | work_lease_renewal::rules::renewal_expiry_millis
#[allow(clippy::too_many_arguments)]
pub async fn renew_workspace_operation(
    rows: &Collection<Document>,
    claimed: &Workspace,
    operation: &ActiveOpLease,
    identity: Document,
    requested_until: &str,
    session: &mut ClientSession,
    versions: fn() -> Document,
    admission_filter: impl FnOnce(&str, u64, &str, Document) -> Result<Document, SandboxStoreError>,
) -> Result<Option<WorkLeaseGrant>, RenewalError> {
    let requested = renewal_expiry_millis(layer2_core::seconds_from_rfc3339(requested_until))
        .map(DateTime::from_millis)
        .ok_or(SandboxStoreError::Conflict)?;
    let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
        .map_err(|_| SandboxStoreError::Conflict)?;
    let next = doc! {"$add": [{"$toLong": "$$NOW"}, lease_ms]};
    let until = doc! {"$dateToString": {
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "date": {"$min": [
            {"$max": [{"$convert": {"input": "$work_lease_expires_at", "to": "date", "onError": Bson::Null, "onNull": Bson::Null}}, requested]},
            {"$toDate": next.clone()},
        ]},
        "timezone": "UTC",
    }};
    let revision =
        signed(claimed.revision, "Workspace claim revision").map_err(SandboxStoreError::Corrupt)?;
    let origin = signed(operation.originating_fence(), "Workspace originating fence")
        .map_err(SandboxStoreError::Corrupt)?;
    let kind = mongodb::bson::serialize_to_bson(&operation.op_kind)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let guard = admission_filter(
        claimed.id.as_str(),
        operation.op_fence,
        claimed.status.name(),
        doc! {"$and": [identity, {
            "revision": revision,
            "op_lease.op_id": &operation.op_id,
            "op_lease.op_kind": kind,
            "op_lease.owner_member": &operation.owner_member,
            "workspace_operation_claim.originating_fence": origin,
            "document_schema_version": versions(),
            "$expr": {"$and": [
                live_workspace_operation_claim(),
                {"$lte": ["$op_lease.lease_until_ms", next.clone()]},
                {"$gt": [requested, "$$NOW"]},
                {"$gt": [until.clone(), {"$dateToString": {
                    "date": "$$NOW", "format": "%Y-%m-%dT%H:%M:%SZ", "timezone": "UTC",
                }}]},
            ]},
        }]},
    )?;
    let row = rows
        .find_one_and_update(
            guard,
            vec![doc! {"$set": {
                "op_lease.lease_until_ms": next,
                "work_lease_expires_at": until.clone(),
                "record.work.lease.expires_at": until,
            }}],
        )
        .return_document(ReturnDocument::After)
        .projection(doc! {
            "work_lease_expires_at": 1,
            "remaining_millis": {"$subtract": [{"$toDate": "$work_lease_expires_at"}, "$$NOW"]},
        })
        .session(&mut *session)
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let until = row
        .get_str("work_lease_expires_at")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let remaining = row
        .get_i64("remaining_millis")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(Some(WorkLeaseGrant::new(until.to_owned(), remaining)?))
}

// formal: core — Render the original positive, bounded and mirrored custody fences. | BSON Document | Use the proved current, admission and origin coordinates in their original tests. | workspace_numbered_renewal::rules::claim_fence_fields
fn operation_fence_matches_claim() -> Document {
    let fields = claim_fence_fields();
    let active = fields.admitted;
    let bound = fields.claimed_admitted;
    let fence = fields.current;
    let origin = fields.origin;
    let valid_origin = |field| {
        doc! {"$and": [
            {"$in": [{"$type": field}, ["int", "long"]]},
            {"$gt": [field, 0_i64]},
            {"$lte": [field, fence]},
        ]}
    };
    doc! {"$and": [
        {"$in": [{"$type": fence}, ["int", "long"]]},
        {"$in": [{"$type": fields.claimed_current}, ["int", "long"]]},
        {"$gt": [fence, 0_i64]},
        {"$eq": [fence, fields.claimed_current]},
        valid_origin(origin),
        {"$eq": [{"$ifNull": [active, fence]}, origin]},
        {"$or": [
            {"$and": [
                {"$eq": [{"$type": active}, "missing"]},
                {"$eq": [{"$type": bound}, "missing"]},
            ]},
            {"$and": [valid_origin(active), valid_origin(bound), {"$eq": [active, bound]}]},
        ]},
    ]}
}

/// The persisted operation must still match the identity captured at acquisition.
/// Ordinary custody can already be restaged inside the takeover transaction.
// formal: core — Match the captured operation and permitted Workspace states. | BSON Document | Keep both lifecycle cases, original phase order and exact binding mirrors. Also decided by workspace_numbered_renewal::rules::claim_labels. | workspace_numbered_renewal::rules::claim_fence_fields
pub fn operation_binding_matches() -> Document {
    let labels = claim_labels();
    doc! {"$and": [
        {"$eq": [{"$type": "$op_lease"}, "object"]},
        {"$eq": [{"$type": "$workspace_operation_claim"}, "object"]},
        {"$in": [{"$type": "$op_lease.lease_until_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$op_lease.deadline_at_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$workspace_operation_claim.deadline_at_ms"}, ["int", "long"]]},
        {"$in": [{"$type": "$workspace_operation_claim.work_fence"}, ["int", "long"]]},
        {"$eq": [{"$type": "$op_lease.op_id"}, "string"]},
        {"$ne": ["$op_lease.op_id", ""]},
        {"$eq": ["$op_lease.op_id", "$workspace_operation_claim.op_id"]},
        {"$eq": ["$op_lease.op_kind", "$workspace_operation_claim.op_kind"]},
        {"$or": [
            {"$and": [{"$eq": ["$status", labels.creating.0]}, {"$eq": ["$op_lease.op_kind", labels.creating.1]}]},
            {"$and": [{"$eq": ["$status", labels.removing.0]}, {"$eq": ["$op_lease.op_kind", labels.removing.1]}]},
        ]},
        operation_fence_matches_claim(),
        {"$eq": ["$op_lease.owner_member", "$workspace_operation_claim.owner_member"]},
        {"$eq": ["$op_lease.phase", "$workspace_operation_claim.phase"]},
        {"$in": ["$op_lease.phase", [labels.phases[0], labels.phases[1]]]},
        {"$eq": ["$op_lease.deadline_at_ms", "$workspace_operation_claim.deadline_at_ms"]},
        {"$gt": ["$workspace_operation_claim.work_fence", 0_i64]},
    ]}
}

// formal: core — Require the bound operation to retain the live ordinary claim. | BSON Document | Match both recorded coordinates and a strict server-time expiry. | workspace_numbered_renewal::rules::live_claim_fields
pub fn live_workspace_operation_claim() -> Document {
    let fields = live_claim_fields();
    doc! {"$and": [
        operation_binding_matches(),
        {"$eq": [fields.fences.0, fields.fences.1]},
        {"$eq": [fields.holders.0, fields.holders.1]},
        {"$gt": [fields.expiry, {"$toLong": fields.clock}]},
    ]}
}
