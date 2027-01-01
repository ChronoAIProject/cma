use async_trait::async_trait;
use cma_types::{WorkspaceId, WorktreeId};

use super::{
    check_record_save, page, store_page_key, worktree_name_occupied, MemoryState, Page, PageRequest,
    SandboxStoreError,
};
use crate::worktree::Worktree;
use crate::create_record;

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

impl<Request> MemoryState<Request> {
    // formal: blocked — HashMap supplies the retained Worktree names and key before insertion. | stored_worktree_name_rule, reserved_creation_rule
    pub fn create_worktree(&mut self, worktree: Worktree) -> Result<(), SandboxStoreError> {
        let reserved = self.worktrees.values().any(|stored| {
            worktree_name_occupied(
                stored.workspace_id.as_str(),
                &stored.name,
                worktree.workspace_id.as_str(),
                &worktree.name,
            )
        });
        let id = worktree.id.clone();
        create_record!(self, worktrees, id, worktree, reserved)
    }

    // formal: no decision — Clone the record at the caller’s exact key.
    pub fn get_worktree(&self, id: &WorktreeId) -> Option<Worktree> {
        self.worktrees.get(id).cloned()
    }

    // formal: core — Pass the stored, the expected and the submitted revision, then replace the record. | store::memory::macros::check_record_save
    pub fn save_worktree(
        &mut self,
        expected_revision: u64,
        worktree: Worktree,
    ) -> Result<(), SandboxStoreError> {
        let id = worktree.id.clone();
        let stored = self.worktrees.get(&id).map(|row| row.revision);
        check_record_save(stored, expected_revision, worktree.revision)?;
        self.worktrees.insert(id, worktree);
        Ok(())
    }

    // formal: blocked — HashMap supplies the Worktree rows for paging by their own IDs. | store_page_key_rule
    pub fn list_worktrees(
        &self,
        workspace_id: &WorkspaceId,
        request: &PageRequest,
    ) -> Result<Page<Worktree>, SandboxStoreError> {
        let values = self
            .worktrees
            .values()
            .filter_map(|worktree| {
                let key = store_page_key(
                    worktree.workspace_id.as_str(),
                    workspace_id.as_str(),
                    worktree.id.as_str(),
                )?;
                Some((key.to_owned(), worktree.clone()))
            })
            .collect();
        page(values, request)
    }
}
