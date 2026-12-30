use async_trait::async_trait;
use cma_types::{WorkspaceId, WorktreeId};

use super::{page, MemoryState, Page, PageRequest, SandboxStoreError};
use crate::worktree::Worktree;
use crate::{create_record, save_record};

#[async_trait]
pub trait WorktreeStore: Send + Sync {
    async fn create_worktree(&self, worktree: Worktree) -> Result<(), SandboxStoreError>;
    async fn get_worktree(&self, id: &WorktreeId) -> Result<Option<Worktree>, SandboxStoreError>;
    async fn save_worktree(
        &self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError>;
    async fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        page: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError>;
}

impl MemoryState {
    pub fn create_worktree(&mut self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        if self.worktrees.values().any(|stored| {
            stored.workspace_id == worktree.workspace_id && stored.name == worktree.name
        }) {
            return Err(SandboxStoreError::Duplicate);
        }
        let id = worktree.id.clone();
        create_record!(self, worktrees, id, worktree)
    }

    pub fn get_worktree(&self, id: &WorktreeId) -> Option<Worktree> {
        self.worktrees.get(id).cloned()
    }

    pub fn save_worktree(
        &mut self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        let id = worktree.id.clone();
        save_record!(self, worktrees, id, expected_revision, worktree)
    }

    pub fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        request: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        let values = self
            .worktrees
            .values()
            .filter(|worktree| &worktree.workspace_id == workspace_id)
            .map(|worktree| (worktree.id.to_string(), worktree.clone()))
            .collect();
        page(values, request)
    }
}
