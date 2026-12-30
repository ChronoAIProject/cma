//! Application trait and startup hook for Worktree persistence.

use cma_core_store::worktrees::worktree_indexes;
pub(super) use cma_core_store::worktrees::{
    read_list_worktree, read_worktree, worktree_document, worktree_replacement_fields,
};
use layer2_core::ids::{WorkspaceId, WorktreeId};
use layer2_core::sandbox::store::{Page, PageRequest, SandboxStoreError, WorktreeStore};
use layer2_core::sandbox::Worktree;
use mongodb::{bson::Document, Collection};

use super::sandbox_mongo::MongoSandboxStore;

pub(super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    crate::store::schema::startup_indexes(collection, worktree_indexes())
        .await
        .map(|_| ())
        .map_err(|error| layer2_core::StoreError::Unavailable(format!("worktree indexes: {error}")))
}

#[async_trait::async_trait]
impl WorktreeStore for MongoSandboxStore {
    async fn create_worktree(&self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        self.core().create_worktree(worktree).await
    }

    async fn get_worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError> {
        self.core().get_worktree(id).await
    }

    async fn save_worktree(
        &self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        self.core().save_worktree(expected_revision, worktree).await
    }

    async fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        page: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        self.core().list_worktrees(workspace_id, page).await
    }
}
