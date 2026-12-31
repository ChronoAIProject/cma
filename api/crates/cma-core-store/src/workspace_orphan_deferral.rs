//! Defer refused standalone Workspace work without acquiring runtime authority.

use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, Workspace};
use mongodb::bson::{doc, Bson, Document};
use mongodb::{options::WriteConcern, Collection};

use crate::{sandbox_storage::signed, work_claim_authority, worktrees::rules::cas_matched_one};

pub mod rules;
use rules::{orphan_next_revision, orphan_parent, OrphanParent};

pub const ORPHAN_RECHECK_SECONDS: i64 = 30;

#[derive(Debug, PartialEq, Eq)]
pub enum OrphanDeferral {
    ParentPresent,
    Skipped,
}

/// `operation` is the exact `op_lease` observed with this revision, or
/// `None` when the observation had none.
// formal: core — Defer the exact observed orphan with one majority update. | BSON and MongoDB driver | Keep the original parent and revision gates, retained operation selector and exact acknowledgment. Also decided by workspace_orphan_deferral::rules::orphan_next_revision, worktrees::rules::cas_matched_one. | workspace_orphan_deferral::rules::orphan_parent
pub async fn defer_orphaned_workspace_operation(
    rows: &Collection<Document>,
    workspace: &Workspace,
    operation: Option<&Document>,
    parent: Option<Sandbox>,
    versions: fn() -> Document,
    record_deferral: fn(&Workspace, &'static str),
) -> Result<OrphanDeferral, SandboxStoreError> {
    // The claim's snapshot may predate a repair. A later repair can race this
    // read, so the child update only delays the next parent check.
    let reason = match orphan_parent(
        workspace.owner.as_str(),
        parent.as_ref().map(|parent| parent.owner.as_str()),
    ) {
        OrphanParent::Missing => "missing_parent",
        OrphanParent::ForeignOwner => "owner_mismatch",
        OrphanParent::Present => return Ok(OrphanDeferral::ParentPresent),
    };
    let retry_at = orphan_retry_at();
    let revision = signed(workspace.revision, "orphaned workspace revision")
        .map_err(SandboxStoreError::Corrupt)?;
    let next_revision = orphan_next_revision(revision).ok_or(SandboxStoreError::Conflict)?;
    let status = mongodb::bson::serialize_to_bson(&workspace.status)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let lease_expiry = workspace
        .work
        .lease
        .as_ref()
        .map_or(Bson::Null, |lease| Bson::String(lease.expires_at.clone()));
    let custody = match operation {
        // An unadmitted observation must not defer custody acquired since its read.
        None => doc! {"op_lease": {"$exists": false}},
        // Admitted custody is deferred only while its exact captured lease
        // is current, matches the Workspace status, and has an integer
        // expiry that has passed by Mongo time.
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
    let result = rows
        .update_one(
            doc! {"$and": [
                {
                    "_id": workspace.id.as_str(),
                    "sandbox_id": workspace.sandbox_id.as_str(),
                    "record.sandbox_id": workspace.sandbox_id.as_str(),
                    "owner": workspace.owner.as_str(),
                    "record.owner": workspace.owner.as_str(),
                    "document_schema_version": versions(),
                    "revision": revision,
                    "record.revision": revision,
                    "status": &status,
                    "record.status": &status,
                    "work_ready_at": &workspace.work.ready_at,
                    "record.work.ready_at": &workspace.work.ready_at,
                    "work_lease_expires_at": &lease_expiry,
                    "record.work.lease.expires_at": lease_expiry,
                    "channel_reuse_cleanup_execution": {"$exists": false},
                    "owned_workspace_cleanup_admission_v1": {"$exists": false},
                },
                custody,
                work_claim_authority::due_unleased(),
            ]},
            vec![doc! {"$set": {
                "work_ready_at": retry_at.clone(),
                "record.work.ready_at": retry_at,
                "revision": next_revision,
                "record.revision": next_revision,
            }}],
        )
        .write_concern(WriteConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    if cas_matched_one(result.modified_count) {
        record_deferral(workspace, reason);
    }
    Ok(OrphanDeferral::Skipped)
}

// formal: no decision — Return the literal MongoDB server-time deferral expression.
pub fn orphan_retry_at() -> Document {
    doc! {"$dateToString": {
        "date": {"$dateAdd": {
            "startDate": "$$NOW",
            "unit": "second",
            "amount": ORPHAN_RECHECK_SECONDS,
        }},
        "format": "%Y-%m-%dT%H:%M:%SZ",
        "timezone": "UTC",
    }}
}
