use layer2_core::profiles::content_digest;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{SandboxStatus, Workspace, WorkspaceStatus, WorkspaceWorkState};

use super::native_create::ColdCreateReceipt;

impl ColdCreateReceipt {
    /// The completed Bootstrap supplies the exact directory and repository
    /// identity. The caller supplies the Workspace profile pinned at admission.
    pub(crate) fn ready_workspace(&self, at: &str) -> Result<Workspace, SandboxStoreError> {
        let invalid = || SandboxStoreError::InvalidTransaction("invalid create Workspace receipt");
        let profile = self.workspace.profile.clone();
        let published = &self.bootstrap.receipt.default_workspace;
        if self.parent.status != SandboxStatus::Provisioning
            || content_digest(&profile.content).ok().as_ref() != Some(&profile.digest)
            || self.workspace.id.as_str() != published.workspace_id
            || profile.content.workspace_name().ok().as_ref() != Some(&published.name)
        {
            return Err(invalid());
        }
        let (origin, source) =
            cma_sandbox_ops::worker::installing_publication::workspace_origin_and_source(
                &self.parent,
                &profile,
                &published.source_commit,
            )
            .ok_or_else(invalid)?;

        let mut workspace = Workspace {
            id: self.workspace.id.clone(),
            sandbox_id: self.parent.id.clone(),
            owner: self.parent.owner.clone(),
            origin,
            profile,
            name: published.name.clone(),
            path: published.path.clone(),
            source,
            resolved_commit: None,
            status: WorkspaceStatus::Ready,
            work: WorkspaceWorkState::new(at.to_owned()),
            next_worktree_number: 1,
            created_at: at.to_owned(),
            ready_at: Some(at.to_owned()),
            failed: None,
            removed_at: None,
            revision: 1,
        };
        workspace.work.execution = self.parent.work.execution;
        workspace
            .record_resolved_commit(published.resolved_commit.clone())
            .map_err(|_| invalid())?;
        workspace
            .validate_for_admission(&self.parent, SandboxStatus::Provisioning)
            .map_err(|_| invalid())?;
        Ok(workspace)
    }
}

#[cfg(test)]
impl ColdCreateReceipt {
    pub(crate) fn for_publication_fixture(
        parent: layer2_core::sandbox::Sandbox,
        credential: layer2_core::sandbox::SandboxCredentialAuthority,
        bootstrap: layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        workspace_id: layer2_core::WorkspaceId,
        profile: layer2_core::profiles::WorkspaceProfileSnapshot,
    ) -> Self {
        Self {
            parent,
            credential,
            bootstrap,
            workspace: super::native_create::ColdWorkspaceSeed {
                id: workspace_id,
                profile,
            },
            pinned_agents: None,
        }
    }
}
