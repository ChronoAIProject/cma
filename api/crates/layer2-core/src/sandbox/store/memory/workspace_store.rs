use super::*;

#[async_trait]
impl WorkspaceStore for InMemorySandboxStore {
    async fn create_workspace(&self, workspace: Workspace) -> Result<(), SandboxStoreError> {
        self.lock().domain.create_workspace(workspace)
    }

    async fn get_workspace(
        &self,
        id: &WorkspaceId,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        Ok(self.lock().domain.get_workspace(id))
    }

    async fn save_workspace(
        &self,
        expected_revision: u64,
        workspace: Workspace,
    ) -> Result<(), SandboxStoreError> {
        self.lock()
            .domain
            .save_workspace(expected_revision, workspace)
    }

    async fn list_workspaces(
        &self,
        sandbox_id: &SandboxId,
        request: &PageRequest,
    ) -> Result<Page<Workspace>, SandboxStoreError> {
        self.lock().domain.list_workspaces(sandbox_id, request)
    }
}
