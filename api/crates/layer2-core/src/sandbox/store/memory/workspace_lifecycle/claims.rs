//! Locked reads and paired writes for in-memory Workspace claims.

use super::*;

pub(super) struct WorkspaceClaimReadback<'a> {
    pub(super) workspace: &'a Workspace,
    pub(super) parent: &'a Sandbox,
    id: &'a WorkspaceId,
    state: &'a State,
}

impl<'a> WorkspaceClaimReadback<'a> {
    // formal: no decision — Read the retained numbered effect for this Workspace key.
    pub(super) fn effect(&self) -> Option<&'a WorkspaceEffectState> {
        self.state.workspace_effects.get(self.id)
    }
}

impl InMemorySandboxStore {
    // formal: blocked — Keep the readback and both inserts under one lock around the checked plan_memory_write. | create_workspace_claim_orders_through_memory_store
    pub(super) fn write_workspace_claim(
        &self,
        id: &WorkspaceId,
        plan: impl FnOnce(
            WorkspaceClaimReadback<'_>,
        )
            -> Result<Option<(Workspace, WorkspaceEffectState)>, SandboxStoreError>,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(workspace) = state.domain.workspaces.get(id) else {
            return Ok(None);
        };
        let parent = state
            .domain
            .sandboxes
            .get(&workspace.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        let readback = WorkspaceClaimReadback {
            workspace,
            parent,
            id,
            state: &state,
        };
        let Some((claimed, effect)) = plan(readback)? else {
            return Ok(None);
        };
        state.domain.workspaces.insert(id.clone(), claimed.clone());
        state.workspace_effects.insert(id.clone(), effect);
        Ok(Some(claimed))
    }
}
