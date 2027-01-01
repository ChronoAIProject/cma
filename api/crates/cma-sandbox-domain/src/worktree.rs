#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worktree_spec.rs");

use serde::{Deserialize, Serialize};

use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

use crate::status::{WorkspaceStatus, WorktreeStatus};
use crate::SandboxModelError;

pub mod naming;
pub mod record;
use record::{worktree_accepted, WorktreeForm, WorktreeParent};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Worktree {
    pub id: WorktreeId,
    pub workspace_id: WorkspaceId,
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub name: String,
    pub path: String,
    pub branch: String,
    pub base_commit: String,
    pub status: WorktreeStatus,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub agent_id: Option<AgentId>,
    pub revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_HOME: &str = "/home/cma/";

/// Borrow the retained Workspace fields needed by Worktree validation.
pub trait WorktreeWorkspace {
    fn id(&self) -> &WorkspaceId;
    fn sandbox_id(&self) -> &SandboxId;
    fn owner(&self) -> &SubjectId;
    fn name(&self) -> &str;
    fn status(&self) -> WorkspaceStatus;
}

impl Worktree {
    // formal: core — Pass the parts of the Workspace and of this Worktree. | worktree::record::worktree_accepted
    pub fn validate_prerequisites(
        &self,
        workspace: &impl WorktreeWorkspace,
    ) -> Result<(), SandboxModelError> {
        worktree_accepted(
            WorktreeParent {
                workspace: workspace.id().as_str(),
                sandbox: workspace.sandbox_id().as_str(),
                owner: workspace.owner().as_str(),
                name: workspace.name(),
                status: workspace.status(),
            },
            WorktreeForm {
                workspace: self.workspace_id.as_str(),
                sandbox: self.sandbox_id.as_str(),
                owner: self.owner.as_str(),
                name: &self.name,
                path: &self.path,
                branch: &self.branch,
                base_commit: &self.base_commit,
                revision: self.revision,
            },
        )
    }

    // Rule — Take an allowed next status with the next revision. A refused step changes nothing.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_step_rule(old(self), final(self), next, result)))]
    pub fn transition(&mut self, next: WorktreeStatus) -> Result<(), SandboxModelError> {
        match self.status.transition(next) {
            Ok(status) => self.update_status(status),
            Err(error) => Err(error),
        }
    }

    /// Cancel an unfinished Agent Worktree after its Sandbox retirement is proved.
    // Rule — Only an unfinished Worktree of an Agent starts its removal, with the next revision. A refusal changes nothing.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_abandon_rule(old(self), final(self), result)))]
    pub fn remove_abandoned_agent_worktree(&mut self) -> Result<(), SandboxModelError> {
        match abandoned_removal_status(self.status, self.agent_id.is_some()) {
            Ok(status) => self.update_status(status),
            Err(error) => Err(error),
        }
    }

    /// Write the status and the next revision, or change nothing.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_update_rule(old(self), final(self), status, result)))]
    fn update_status(&mut self, status: WorktreeStatus) -> Result<(), SandboxModelError> {
        let revision = match worktree_status_revision(self.revision) {
            Ok(revision) => revision,
            Err(error) => return Err(error),
        };
        self.status = status;
        self.revision = revision;
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_status_revision_rule(revision, result)))]
pub fn worktree_status_revision(revision: u64) -> Result<u64, SandboxModelError> {
    match revision.checked_add(1) {
        Some(next) => Ok(next),
        None => Err(SandboxModelError::InvalidValue {
            field: "worktree.revision",
        }),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures worktree_removal_status_rule(status, has_agent, result)))]
pub fn abandoned_removal_status(
    status: WorktreeStatus,
    has_agent: bool,
) -> Result<WorktreeStatus, SandboxModelError> {
    if matches!(status, WorktreeStatus::Creating) && has_agent {
        Ok(WorktreeStatus::Removing)
    } else {
        Err(SandboxModelError::InvalidValue { field: "worktree" })
    }
}
