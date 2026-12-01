use layer2_core::profiles::{content_digest, WorkspaceLocation};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    SandboxOrigin, SandboxStatus, Workspace, WorkspaceOrigin, WorkspaceSource, WorkspaceStatus,
    WorkspaceWorkState,
};

use super::native_create::ColdCreateReceipt;

impl ColdCreateReceipt {
    /// Project the validated Phase B receipt into the successor aggregate that
    /// the numbered in-memory terminal writer publishes atomically with its
    /// Workspace children.
    #[cfg(test)]
    pub(crate) fn active_parent(
        &self,
        ctx: &super::fenced_timeout::OperationContext,
        at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        if self.parent.status != SandboxStatus::Provisioning
            || self.parent.id != ctx.sandbox_id
            || self.parent.in_flight_operation() != Some(&ctx.lease)
            || self.credential.generation != 1
            || self.bootstrap.authority_fence != ctx.lease.op_fence
            || self.bootstrap.receipt.rt_op_id
                != ctx.keys().supervisor_operation_key("bootstrap").as_str()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut active = self.parent.clone();
        active.credential.current = Some(self.credential.clone());
        active.credential.delivered = true;
        active.credential.key_generation = 1;
        active.work.settle(at.to_owned());
        active.status = SandboxStatus::Active;
        active.revision = active
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        active.updated_at = at.to_owned();
        active.failure = None;
        active
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(active)
    }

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
        let origin = match self.parent.profile.content.workspace_profiles.first() {
            Some(reference)
                if reference.id == profile.id && reference.revision == profile.revision =>
            {
                WorkspaceOrigin::SandboxProfile { index: 0 }
            }
            Some(_) => return Err(invalid()),
            None => WorkspaceOrigin::Manual,
        };
        let valid_commit = |id: &str| {
            matches!(id.len(), 40 | 64)
                && id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        };
        let source = match (&profile.content.location, &published.source_commit) {
            (WorkspaceLocation::Directory { .. }, None) => WorkspaceSource::Empty,
            (WorkspaceLocation::GitRepository { url, reference }, None) => {
                WorkspaceSource::GitRepository {
                    url: url.clone(),
                    reference: reference.clone(),
                }
            }
            (
                WorkspaceLocation::RepositorySnapshot {
                    url,
                    reference,
                    connection_id,
                },
                Some(resolved),
            ) if valid_commit(resolved)
                && reference
                    .as_deref()
                    .filter(|reference| super::initial_runtime::valid_commit(reference))
                    .map_or(connection_id.is_none(), |pinned| {
                        resolved.eq_ignore_ascii_case(pinned)
                    }) =>
            {
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                    source_commit: Some(resolved.clone()),
                }
            }
            (
                WorkspaceLocation::PublicRepositorySnapshot {
                    url,
                    commit,
                    operation_id,
                },
                Some(resolved),
            ) if valid_commit(resolved)
                && commit == resolved
                && origin == (WorkspaceOrigin::SandboxProfile { index: 0 })
                && matches!(&self.parent.origin, SandboxOrigin::Lifecycle { operation_id: origin } if origin == operation_id) =>
            {
                WorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: commit.clone(),
                    source_commit: Some(resolved.clone()),
                }
            }
            _ => return Err(invalid()),
        };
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
