//! Application trait and startup hook for Workspace persistence.

use cma_core_store::workspaces::{new_workspace_document, workspace_indexes, WorkspaceWrite};
pub(super) use cma_core_store::workspaces::{
    read_list_workspace, read_workspace, scoped_claim_filter, shard_ids, workspace_document,
    workspace_replacement_fields,
};
use layer2_core::ids::{SandboxId, WorkspaceId};
use layer2_core::sandbox::store::{
    Page, PageRequest, SandboxStoreError, SandboxTransaction, SandboxTransactionStore,
    WorkAuthority, WorkspaceStore,
};
use layer2_core::sandbox::{SandboxEventKind, Workspace};
use mongodb::{bson::Document, Collection};

use super::sandbox_mongo::MongoSandboxStore;

#[cfg(test)]
mod mongo_integration_tests;

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, workspace_indexes())
        .await
        .map(|_| ())
        .map_err(|error| {
            layer2_core::StoreError::Unavailable(format!("workspace indexes: {error}"))
        })
}

#[async_trait::async_trait]
impl WorkspaceStore for MongoSandboxStore {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        self.core()
            .insert_retirement_child(
                &self.workspaces,
                &workspace.sandbox_id,
                new_workspace_document(&workspace)?,
                super::work_schema::query,
            )
            .await
    }

    async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.core().get_workspace(id).await
    }

    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        let write = self
            .core()
            .workspace_write(expected_revision, &workspace, WorkAuthority::active())
            .await?;
        match write {
            WorkspaceWrite::AppendReady {
                event_at,
                resolved_commit,
            } => {
                self.commit(SandboxTransaction::SaveWorkspaceAndAppend {
                    repository_runtime: None,
                    expected_revision,
                    event_at,
                    event: SandboxEventKind::WorkspaceReady {
                        workspace_id: workspace.id.clone(),
                        resolved_commit,
                    },
                    workspace: Box::new(workspace),
                })
                .await
            }
            WorkspaceWrite::Publish(current) => {
                super::work_publication::workspace::save(self, &current, &workspace).await
            }
            WorkspaceWrite::Replace => {
                self.core()
                    .replace_workspace(expected_revision, &workspace)
                    .await
            }
        }
    }

    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        self.core().list_workspaces(sandbox_id, page).await
    }
}
