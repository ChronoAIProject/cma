//! Retain the parent read and telemetry at the existing Workspace worker boundary.
use cma_core_store::workspace_orphan_deferral;
use layer2_core::sandbox::{
    store::{SandboxStore, SandboxStoreError},
    Workspace,
};
use mongodb::bson::Document;

use crate::store::{sandbox_mongo::MongoSandboxStore, work_schema};

pub(in crate::store) use workspace_orphan_deferral::OrphanDeferral;

impl MongoSandboxStore {
    pub(in crate::store) async fn defer_orphaned_workspace(
        &self,
        workspace: &Workspace,
    ) -> Result<OrphanDeferral, SandboxStoreError> {
        self.defer_orphaned_workspace_operation(workspace, None)
            .await
    }

    pub(in crate::store) async fn defer_orphaned_workspace_operation(
        &self,
        workspace: &Workspace,
        operation: Option<&Document>,
    ) -> Result<OrphanDeferral, SandboxStoreError> {
        let parent = self.get_sandbox(&workspace.sandbox_id).await?;
        workspace_orphan_deferral::defer_orphaned_workspace_operation(
            &self.workspaces,
            workspace,
            operation,
            parent,
            work_schema::versions,
            record_deferral,
        )
        .await
    }
}

fn record_deferral(workspace: &Workspace, reason: &'static str) {
    metrics::counter!("cma_workspace_orphan_deferrals_total", "reason" => reason).increment(1);
    tracing::debug!(
        workspace_id = %workspace.id,
        sandbox_id = %workspace.sandbox_id,
        reason,
        due_at = workspace.work.ready_at,
        recheck_seconds = workspace_orphan_deferral::ORPHAN_RECHECK_SECONDS,
        "Deferred Workspace lifecycle work after parent refusal"
    );
}
