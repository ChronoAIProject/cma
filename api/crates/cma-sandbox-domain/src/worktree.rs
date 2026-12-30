use serde::{Deserialize, Serialize};

use cma_types::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

use crate::status::{WorkspaceStatus, WorktreeStatus};
use crate::SandboxModelError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<AgentId>,
    pub revision: u64,
}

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
    // formal: open — Prove retained lineage and exact path, branch, and revision validation.
    pub fn validate_prerequisites(
        &self,
        workspace: &impl WorktreeWorkspace,
    ) -> Result<(), SandboxModelError> {
        if workspace.id() != &self.workspace_id
            || workspace.sandbox_id() != &self.sandbox_id
            || workspace.owner() != &self.owner
        {
            return Err(SandboxModelError::Prerequisite {
                resource: "worktree",
                detail: "workspace lineage does not match",
            });
        }
        if workspace.status() != WorkspaceStatus::Ready {
            return Err(SandboxModelError::Prerequisite {
                resource: "worktree",
                detail: "workspace is not ready",
            });
        }
        let number = self
            .name
            .strip_prefix("wt-")
            .and_then(|n| n.parse::<u64>().ok());
        if number.is_none_or(|number| number == 0)
            || self.path
                != format!(
                    "{}{}/.worktrees/{}",
                    SANDBOX_HOME,
                    workspace.name(),
                    self.name
                )
            || self.branch != format!("cma/{}", self.name)
            || self.base_commit.trim().is_empty()
            || self.revision == 0
        {
            return Err(SandboxModelError::invalid_value("worktree"));
        }
        Ok(())
    }

    // formal: open — Prove the status error precedence and exact revision update.
    pub fn transition(&mut self, next: WorktreeStatus) -> Result<(), SandboxModelError> {
        let status = self.status.transition(next)?;
        self.update_status(status)
    }

    /// Cancel an unfinished Agent Worktree after its Sandbox retirement is proved.
    // formal: open — Prove unfinished Agent ownership and the exact removal revision write.
    pub fn remove_abandoned_agent_worktree(&mut self) -> Result<(), SandboxModelError> {
        if self.status != WorktreeStatus::Creating || self.agent_id.is_none() {
            return Err(SandboxModelError::invalid_value("worktree"));
        }
        self.update_status(WorktreeStatus::Removing)
    }

    // formal: open — Prove the revision overflow and exact state update before returning.
    fn update_status(&mut self, status: WorktreeStatus) -> Result<(), SandboxModelError> {
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("worktree.revision"))?;
        self.status = status;
        self.revision = revision;
        Ok(())
    }
}
