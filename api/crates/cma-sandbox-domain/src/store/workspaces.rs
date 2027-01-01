use async_trait::async_trait;
use cma_types::{SandboxId, WorkspaceId};

use crate::execution::validate_provisioning_successor;
use crate::workspace::Workspace;
use crate::create_record;

use super::{
    check_guarded_save, page, store_page_key, workspace_name_occupied, MemoryState, Page, PageRequest,
    SandboxStoreError,
};

#[async_trait]
pub trait WorkspaceStore: Send + Sync {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError>;
    async fn get_workspace(&self, id: &WorkspaceId)
        -> Result<Option<Workspace>, SandboxStoreError>;
    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError>;
    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        page: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError>;
}

impl<Request> MemoryState<Request> {
    // formal: blocked — HashMap supplies the retained Workspace names and key before insertion. | stored_workspace_name_rule, reserved_creation_rule
    pub fn create_workspace(&mut self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        let reserved = self.workspaces.values().any(|stored| {
            workspace_name_occupied(
                stored.sandbox_id.as_str(),
                &stored.name,
                workspace.sandbox_id.as_str(),
                &workspace.name,
                stored.removed_at.is_some(),
            )
        });
        let id = workspace.id.clone();
        create_record!(self, workspaces, id, workspace, reserved)
    }

    // formal: no decision — Clone the record at the caller’s exact key.
    pub fn get_workspace(&self, id: &WorkspaceId) -> Option<Workspace> {
        self.workspaces.get(id).cloned()
    }

    // formal: core — Pass the stored revision only for an admitted successor of the execution, then replace the record. | store::memory::macros::check_guarded_save
    pub fn save_workspace(
        &mut self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        let id = workspace.id.clone();
        let guarded = self.workspaces.get(&id).map(|current| {
            validate_provisioning_successor(current.work.execution, workspace.work.execution)
                .map(|()| current.revision)
                .map_err(|_| SandboxStoreError::Conflict)
        });
        check_guarded_save(guarded, expected_revision, workspace.revision)?;
        self.workspaces.insert(id, workspace);
        Ok(())
    }

    // formal: blocked — HashMap supplies the Workspace rows for paging by their own IDs. | store_page_key_rule
    pub fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        request: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        let values = self
            .workspaces
            .values()
            .filter_map(|workspace| {
                let key = store_page_key(
                    workspace.sandbox_id.as_str(),
                    sandbox_id.as_str(),
                    workspace.id.as_str(),
                )?;
                Some((key.to_owned(), workspace.clone()))
            })
            .collect();
        page(values, request)
    }
}
