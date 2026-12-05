use std::collections::BTreeSet;
use std::sync::Arc;

use crate::account_deletion::{AccountStanding, OwnerSessionAuthority};
use crate::resource_access::{
    AccessError, ResourceAccessError, ResourceAccessService, ResourceAccessStoreError,
    ResourceCapability, ResourceOwner, ResourcePolicyFence, ResourceTarget,
};
use crate::{Caller, WorkspaceId, WorktreeId};

use super::super::workspace::SANDBOX_HOME;
use super::super::{
    Sandbox, SandboxStatus, SandboxStoreError, Workspace, WorkspaceStatus, Worktree, WorktreeStatus,
};
use super::policy::portable_component;

pub const MAX_ARCHIVE_WORKTREES: usize = 64;

pub struct ArchiveSourceSnapshot {
    pub sandbox: Sandbox,
    pub workspace: Workspace,
    /// Includes one lookahead when the active Worktree limit is exceeded.
    pub worktrees: Vec<Worktree>,
}

#[async_trait::async_trait]
pub trait WorkspaceArchiveReadStore: Send + Sync {
    async fn read_source_snapshot(
        &self,
        workspace_id: &WorkspaceId,
    ) -> Result<Option<ArchiveSourceSnapshot>, SandboxStoreError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ArchiveSourceError {
    #[error("verified personal owner session required")]
    OwnerSessionRequired,
    #[error("account deletion is in progress")]
    AccountDeletionInProgress,
    #[error("resource not found")]
    NotFound,
    #[error("workspace archive source is not ready")]
    NotReady,
    #[error("workspace archive source is unavailable")]
    Unavailable,
    #[error("workspace archive source changed")]
    Changed,
    #[error("workspace archive worktree limit exceeded")]
    WorktreeLimit,
}

#[derive(PartialEq, Eq)]
pub struct ArchiveRoot {
    worktree_id: Option<WorktreeId>,
    path: String,
    revision: u64,
}

impl ArchiveRoot {
    pub fn worktree_id(&self) -> Option<&WorktreeId> {
        self.worktree_id.as_ref()
    }

    /// Relative to the Sandbox user's home.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn archive_prefix(&self) -> String {
        self.worktree_id
            .as_ref()
            .map_or_else(|| "project/".into(), |id| format!("worktrees/{id}/"))
    }
}

/// Domain evidence for opening a request-scoped source. The Runtime adapter
/// still has to prove the recorded identity against the running process.
pub struct AuthorizedArchiveRoots {
    sandbox: Sandbox,
    workspace: Workspace,
    policy: ResourcePolicyFence,
    roots: Vec<ArchiveRoot>,
}

impl AuthorizedArchiveRoots {
    pub fn sandbox(&self) -> &Sandbox {
        &self.sandbox
    }

    pub fn roots(&self) -> &[ArchiveRoot] {
        &self.roots
    }

    pub fn workspace_id(&self) -> &WorkspaceId {
        &self.workspace.id
    }

    pub fn workspace_name(&self) -> &str {
        &self.workspace.name
    }
}

pub struct WorkspaceArchiveSources {
    access: Arc<ResourceAccessService>,
    standing: Arc<dyn AccountStanding>,
    store: Arc<dyn WorkspaceArchiveReadStore>,
}

impl WorkspaceArchiveSources {
    pub fn new(
        access: Arc<ResourceAccessService>,
        standing: Arc<dyn AccountStanding>,
        store: Arc<dyn WorkspaceArchiveReadStore>,
    ) -> Self {
        Self {
            access,
            standing,
            store,
        }
    }

    pub async fn capture(
        &self,
        caller: &Caller,
        authority: Option<&OwnerSessionAuthority>,
        workspace_id: &WorkspaceId,
    ) -> Result<AuthorizedArchiveRoots, ArchiveSourceError> {
        if authority.is_none_or(|authority| authority.subject() != &caller.subject) {
            return Err(ArchiveSourceError::OwnerSessionRequired);
        }
        self.check_standing(caller).await?;
        let target = ResourceTarget::Workspace {
            workspace_id: workspace_id.clone(),
        };
        let capability = ResourceCapability::ViewDetails;
        let authorized = self
            .access
            .authorize_personal(caller, &target, capability)
            .await
            .map_err(access_error)?;
        if !matches!(authorized.snapshot.scope(&target).map_err(|error| access_error(error.into()))?.owner,
            ResourceOwner::Person { subject } if subject == caller.subject)
        {
            return Err(ArchiveSourceError::NotFound);
        }

        let snapshot = self
            .store
            .read_source_snapshot(workspace_id)
            .await
            .map_err(|_| ArchiveSourceError::Unavailable)?
            .ok_or(ArchiveSourceError::Changed)?;
        let current = self
            .access
            .current_read_snapshot(&authorized, &target, capability)
            .await
            .map_err(access_error)?;
        self.check_standing(caller).await?;
        for lineage in [&authorized.snapshot.lineage, &current.lineage] {
            if lineage.workspace.as_ref() != Some(&snapshot.workspace)
                || !same_sandbox_source(&lineage.sandbox, &snapshot.sandbox)
            {
                return Err(ArchiveSourceError::Changed);
            }
        }
        let roots = archive_roots(&snapshot)?;
        tracing::debug!(
            root_count = roots.len(),
            "Workspace archive source captured"
        );
        Ok(AuthorizedArchiveRoots {
            sandbox: snapshot.sandbox,
            workspace: snapshot.workspace,
            policy: current.fence(),
            roots,
        })
    }

    pub async fn revalidate(
        &self,
        caller: &Caller,
        authority: Option<&OwnerSessionAuthority>,
        captured: &AuthorizedArchiveRoots,
    ) -> Result<(), ArchiveSourceError> {
        let current = self
            .capture(caller, authority, &captured.workspace.id)
            .await
            .map_err(|error| match error {
                ArchiveSourceError::NotReady | ArchiveSourceError::WorktreeLimit => {
                    ArchiveSourceError::Changed
                }
                error => error,
            })?;
        if current.policy != captured.policy
            || !same_sandbox_source(&current.sandbox, &captured.sandbox)
            || current.workspace != captured.workspace
            || current.roots != captured.roots
        {
            return Err(ArchiveSourceError::Changed);
        }
        Ok(())
    }

    async fn check_standing(&self, caller: &Caller) -> Result<(), ArchiveSourceError> {
        match self.standing.authoritative(&caller.subject).await {
            Ok(false) => Ok(()),
            Ok(true) => Err(ArchiveSourceError::AccountDeletionInProgress),
            Err(_) => Err(ArchiveSourceError::Unavailable),
        }
    }
}

fn access_error(error: ResourceAccessError) -> ArchiveSourceError {
    match error {
        ResourceAccessError::AccountDeletionInProgress => {
            ArchiveSourceError::AccountDeletionInProgress
        }
        ResourceAccessError::Access(AccessError::NotFound | AccessError::Forbidden)
        | ResourceAccessError::Store(ResourceAccessStoreError::NotFound) => {
            ArchiveSourceError::NotFound
        }
        ResourceAccessError::Store(ResourceAccessStoreError::Conflict) => {
            ArchiveSourceError::Changed
        }
        _ => ArchiveSourceError::Unavailable,
    }
}

fn same_sandbox_source(left: &Sandbox, right: &Sandbox) -> bool {
    left.id == right.id
        && left.revision == right.revision
        && left.owner == right.owner
        && left.created_at == right.created_at
        && left.profile == right.profile
        && left.status == right.status
        && left.runtime == right.runtime
        && left.lifecycle.home == right.lifecycle.home
        && left.lifecycle.operation == right.lifecycle.operation
        && left.lifecycle.runtime_image_origin == right.lifecycle.runtime_image_origin
        && left.lifecycle.retained_startup_policy == right.lifecycle.retained_startup_policy
}

fn archive_roots(snapshot: &ArchiveSourceSnapshot) -> Result<Vec<ArchiveRoot>, ArchiveSourceError> {
    let ArchiveSourceSnapshot {
        sandbox,
        workspace,
        worktrees,
    } = snapshot;
    if workspace.status == WorkspaceStatus::Removed || sandbox.status == SandboxStatus::Retired {
        return Err(ArchiveSourceError::NotFound);
    }
    if sandbox.status != SandboxStatus::Active
        || sandbox.lifecycle.operation.is_some()
        || workspace.status != WorkspaceStatus::Ready
        || workspace.work.step.is_pending()
        || workspace.work.lease.is_some()
        || !sandbox.credential.delivered
        || sandbox.runtime.as_ref().is_none_or(|runtime| {
            runtime.boot_id.is_none()
                || !runtime.valid_boot_id()
                || runtime
                    .provision_generation
                    .is_none_or(|generation| generation == 0)
                || runtime.runtime_id.is_empty()
                || runtime.runtime_version.is_empty()
        })
    {
        return Err(ArchiveSourceError::NotReady);
    }
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .filter(|home| home.request.policy.mounts_full_home())
        .ok_or(ArchiveSourceError::NotReady)?;
    home.validate_for(sandbox.id.as_str())
        .map_err(|_| ArchiveSourceError::Unavailable)?;
    workspace
        .validate_prerequisites(sandbox)
        .map_err(|_| ArchiveSourceError::Unavailable)?;
    if worktrees.len() > MAX_ARCHIVE_WORKTREES {
        return Err(ArchiveSourceError::WorktreeLimit);
    }

    let mut roots = vec![root(None, &workspace.path, workspace.revision)?];
    let mut ids = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for worktree in worktrees {
        if worktree.status != WorktreeStatus::Ready {
            return Err(ArchiveSourceError::NotReady);
        }
        worktree
            .validate_prerequisites(workspace)
            .map_err(|_| ArchiveSourceError::Unavailable)?;
        let id = worktree.id.as_str();
        if !portable_component(id)
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            || !ids.insert(id.to_ascii_lowercase())
            || !paths.insert(&worktree.path)
        {
            return Err(ArchiveSourceError::Unavailable);
        }
        roots.push(root(
            Some(worktree.id.clone()),
            &worktree.path,
            worktree.revision,
        )?);
    }
    roots.sort_by(|left, right| left.worktree_id.cmp(&right.worktree_id));
    Ok(roots)
}

fn root(
    worktree_id: Option<WorktreeId>,
    path: &str,
    revision: u64,
) -> Result<ArchiveRoot, ArchiveSourceError> {
    let path = path
        .strip_prefix(SANDBOX_HOME)
        .ok_or(ArchiveSourceError::Unavailable)?;
    Ok(ArchiveRoot {
        worktree_id,
        path: path.into(),
        revision,
    })
}

#[cfg(test)]
pub(super) mod tests;
