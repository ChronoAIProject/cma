//! Defer refused standalone Workspace work without acquiring runtime authority.

use cma_core_store::workspace_worker_store::orphan::{
    self as orphan_store, DeferralObservation, ORPHAN_RECHECK_SECONDS,
};
use cma_core_store::workspace_worker_store::orphan_rules::{deferral_reason, deferral_revision};
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::sandbox::Workspace;
use mongodb::bson::Document;

use crate::store::sandbox_mongo::{signed, MongoSandboxStore};
use crate::store::{work_claim_authority, work_schema};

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
        let parent = self.get_sandbox(&workspace.sandbox_id).await?;
        let Some(reason) = deferral_reason(
            workspace.owner.as_str(),
            parent.as_ref().map(|parent| parent.owner.as_str()),
        ) else {
            return Ok(OrphanDeferral::ParentPresent);
        };
        let revision = signed(workspace.revision, "orphaned workspace revision")
            .map_err(SandboxStoreError::Corrupt)?;
        let next_revision = deferral_revision(revision).ok_or(SandboxStoreError::Conflict)?;
        let status = mongodb::bson::serialize_to_bson(&workspace.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let observed = DeferralObservation {
            id: workspace.id.as_str(),
            sandbox: workspace.sandbox_id.as_str(),
            owner: workspace.owner.as_str(),
            revision,
            status: &status,
            ready_at: &workspace.work.ready_at,
            work_lease_expiry: workspace
                .work
                .lease
                .as_ref()
                .map(|lease| lease.expires_at.as_str()),
            operation,
        };
        let applied = orphan_store::defer(
            &self.workspaces,
            &observed,
            work_schema::versions(),
            work_claim_authority::due_unleased(),
            next_revision,
        )
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
        if applied {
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
