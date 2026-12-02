use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

use super::store::AgentSkillResultGuard;
use super::{SandboxModelError, Workspace, WorkspaceStatus, WorktreeStatus};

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

impl Worktree {
    pub fn validate_prerequisites(&self, workspace: &Workspace) -> Result<(), SandboxModelError> {
        if workspace.id != self.workspace_id
            || workspace.sandbox_id != self.sandbox_id
            || workspace.owner != self.owner
        {
            return Err(SandboxModelError::Prerequisite {
                resource: "worktree",
                detail: "workspace lineage does not match",
            });
        }
        if workspace.status != WorkspaceStatus::Ready {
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
                    super::workspace::SANDBOX_HOME,
                    workspace.name,
                    self.name
                )
            || !AgentSkillResultGuard::matches_worktree_branch(&self.name, &self.branch)
            || self.base_commit.trim().is_empty()
            || self.revision == 0
        {
            return Err(SandboxModelError::invalid_value("worktree"));
        }
        Ok(())
    }

    pub fn transition(&mut self, next: WorktreeStatus) -> Result<(), SandboxModelError> {
        let status = self.status.transition(next)?;
        self.update_status(status)
    }

    /// Cancel an unfinished Agent Worktree after its Sandbox retirement is proved.
    pub fn remove_abandoned_agent_worktree(&mut self) -> Result<(), SandboxModelError> {
        if self.status != WorktreeStatus::Creating || self.agent_id.is_none() {
            return Err(SandboxModelError::invalid_value("worktree"));
        }
        self.update_status(WorktreeStatus::Removing)
    }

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

#[cfg(test)]
mod tests {
    use super::super::tests::{workspace, worktree};
    use crate::DeterministicKeyTree;

    #[test]
    fn prerequisites_accept_only_the_worktree_name_and_canonical_open_digest() {
        let workspace = workspace();
        let mut worktree = worktree();
        let effect = DeterministicKeyTree::new("agt_test", "open-operation", 1)
            .supervisor_operation_key("open_agent_complete");
        let digest = effect.as_str();
        worktree.validate_prerequisites(&workspace).unwrap();

        worktree.branch = format!("cma/wt-1-{digest}");
        worktree.validate_prerequisites(&workspace).unwrap();

        for invalid in [
            format!("other/wt-1-{digest}"),
            format!("cma/wt-2-{digest}"),
            format!("cma/wt-1{digest}"),
            format!("cma/wt-1-{}", &digest[..63]),
            format!("cma/wt-1-{digest}0"),
            format!("cma/wt-1-{}", digest.to_ascii_uppercase()),
            format!("cma/wt-1-{}g", &digest[..63]),
            format!("cma/wt-1-{digest}/extra"),
        ] {
            worktree.branch = invalid;
            assert!(
                worktree.validate_prerequisites(&workspace).is_err(),
                "accepted an invalid Worktree branch: {}",
                worktree.branch
            );
        }
    }
}
