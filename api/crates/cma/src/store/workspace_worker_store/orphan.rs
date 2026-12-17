//! Defer refused standalone Workspace work without acquiring runtime authority.

use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::sandbox::Workspace;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::WriteConcern;

use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::{work_claim_authority, work_schema};

const ORPHAN_RECHECK_SECONDS: i64 = 30;

#[derive(Debug, PartialEq, Eq)]
pub(in crate::store) enum OrphanDeferral {
    ParentPresent,
    Skipped,
}

impl MongoSandboxStore {
    pub(in crate::store) async fn defer_orphaned_workspace(
        &self,
        workspace: &Workspace,
    ) -> Result<OrphanDeferral, SandboxStoreError> {
        self.defer_orphaned_workspace_operation(workspace, None)
            .await
    }

    /// `operation` is the exact `op_lease` observed with this revision, or
    /// `None` when the observation had none.
    pub(in crate::store) async fn defer_orphaned_workspace_operation(
        &self,
        workspace: &Workspace,
        operation: Option<&Document>,
    ) -> Result<OrphanDeferral, SandboxStoreError> {
        // The claim's snapshot may predate a repair. A later repair can race this
        // read, so the child update only delays the next parent check.
        let reason = match self.get_sandbox(&workspace.sandbox_id).await? {
            None => "missing_parent",
            Some(parent) if parent.owner != workspace.owner => "owner_mismatch",
            Some(_) => return Ok(OrphanDeferral::ParentPresent),
        };
        let retry_at = doc! {"$dateToString": {
            "date": {"$dateAdd": {
                "startDate": "$$NOW",
                "unit": "second",
                "amount": ORPHAN_RECHECK_SECONDS,
            }},
            "format": "%Y-%m-%dT%H:%M:%SZ",
            "timezone": "UTC",
        }};
        let revision = signed(workspace.revision, "orphaned workspace revision")
            .map_err(SandboxStoreError::Corrupt)?;
        let next_revision = revision.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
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
        let result = self
            .workspaces
            .update_one(
                doc! {"$and": [
                    {
                        "_id": workspace.id.as_str(),
                        "sandbox_id": workspace.sandbox_id.as_str(),
                        "record.sandbox_id": workspace.sandbox_id.as_str(),
                        "owner": workspace.owner.as_str(),
                        "record.owner": workspace.owner.as_str(),
                        "document_schema_version": work_schema::versions(),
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
        if result.modified_count == 1 {
            metrics::counter!("cma_workspace_orphan_deferrals_total", "reason" => reason)
                .increment(1);
            tracing::debug!(
                workspace_id = %workspace.id,
                sandbox_id = %workspace.sandbox_id,
                reason,
                due_at = workspace.work.ready_at,
                recheck_seconds = ORPHAN_RECHECK_SECONDS,
                "Deferred Workspace lifecycle work after parent refusal"
            );
        }
        Ok(OrphanDeferral::Skipped)
    }
}
