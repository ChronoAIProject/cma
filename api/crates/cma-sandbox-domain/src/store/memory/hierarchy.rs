use cma_types::{SandboxId, WorkspaceId};

use crate::sandbox::hierarchy_records::{HierarchyCounts, SandboxHierarchyRecord};
use crate::sandbox::hierarchy_selection::count_hierarchy_child;
use crate::store::store_parent_matches;
use crate::worktree::Worktree;

use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: blocked — HashMap supplies each retained child once. | hierarchy_count_rule
    pub fn hierarchy_counts(&self, sandbox_id: &SandboxId) -> HierarchyCounts {
        let id = sandbox_id.as_str();
        HierarchyCounts {
            workspaces: self.workspaces.values().fold(0, |count, workspace| {
                count_hierarchy_child(workspace.sandbox_id.as_str(), id, count)
            }),
            worktrees: self.worktrees.values().fold(0, |count, worktree| {
                count_hierarchy_child(worktree.sandbox_id.as_str(), id, count)
            }),
            agents: self.agents.values().fold(0, |count, agent| {
                count_hierarchy_child(agent.sandbox_id.as_str(), id, count)
            }),
        }
    }

    // formal: blocked — HashMap supplies the Worktrees, cloned for the selected Workspace. | store_parent_rule
    pub fn workspace_hierarchy_worktrees(&self, id: &WorkspaceId) -> Vec<Worktree> {
        self.worktrees
            .values()
            .filter(|value| store_parent_matches(value.workspace_id.as_str(), id.as_str()))
            .cloned()
            .collect()
    }
}

impl<Request: Clone> MemoryState<Request> {
    // formal: blocked — HashMap supplies the requested parent and all three retained child maps. | store_parent_rule
    pub fn sandbox_hierarchy(&self, sandbox_id: &SandboxId) -> Option<SandboxHierarchyRecord<Request>> {
        let sandbox = self.get_sandbox(sandbox_id)?;
        let id = sandbox_id.as_str();
        Some(SandboxHierarchyRecord {
            credential_renewal_requires_approval: false,
            credential_renewal_agent_id: None,
            sandbox,
            workspaces: self
                .workspaces
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .cloned()
                .collect(),
            worktrees: self
                .worktrees
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .cloned()
                .collect(),
            agents: self
                .agents
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .cloned()
                .collect(),
        })
    }
}
