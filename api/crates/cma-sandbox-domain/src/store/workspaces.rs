use async_trait::async_trait;
use cma_types::{SandboxId, WorkspaceId};

use crate::execution::ProvisioningExecution;
use crate::workspace::Workspace;
use crate::{create_record, save_record};

use super::{page, MemoryState, Page, PageRequest, SandboxStoreError};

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

impl MemoryState {
    pub fn create_workspace(&mut self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        if self.workspaces.values().any(|stored| {
            stored.sandbox_id == workspace.sandbox_id
                && stored.name == workspace.name
                && stored.removed_at.is_none()
        }) {
            return Err(SandboxStoreError::Duplicate);
        }
        let id = workspace.id.clone();
        create_record!(self, workspaces, id, workspace)
    }

    pub fn get_workspace(&self, id: &WorkspaceId) -> Option<Workspace> {
        self.workspaces.get(id).cloned()
    }

    pub fn save_workspace(
        &mut self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        let id = workspace.id.clone();
        if self.workspaces.get(&id).is_some_and(|current| {
            ProvisioningExecution::validate_successor(current.work.execution, workspace.work.execution)
                .is_err()
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        save_record!(self, workspaces, id, expected_revision, workspace)
    }

    pub fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        request: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        let values = self
            .workspaces
            .values()
            .filter(|workspace| &workspace.sandbox_id == sandbox_id)
            .map(|workspace| (workspace.id.to_string(), workspace.clone()))
            .collect();
        page(values, request)
    }
}
