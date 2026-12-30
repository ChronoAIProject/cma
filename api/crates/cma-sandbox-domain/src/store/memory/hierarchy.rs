use cma_types::{SandboxId, WorkspaceId};

use crate::sandbox::hierarchy_records::{HierarchyCounts, SandboxHierarchyRecord};
use crate::store::store_parent_matches;
use crate::worktree::Worktree;

use super::MemoryState;

impl<Request> MemoryState<Request> {
    // formal: open — Prove all three unfiltered child counts for the exact Sandbox.
    pub fn hierarchy_counts(&self, sandbox_id: &SandboxId) -> HierarchyCounts {
        let id = sandbox_id.as_str();
        HierarchyCounts {
            workspaces: self
                .workspaces
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .count() as u64,
            worktrees: self
                .worktrees
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .count() as u64,
            agents: self
                .agents
                .values()
                .filter(|value| store_parent_matches(value.sandbox_id.as_str(), id))
                .count() as u64,
        }
    }

    // formal: open — Prove that the projection contains every Worktree of the selected Workspace.
    pub fn workspace_hierarchy_worktrees(&self, id: &WorkspaceId) -> Vec<Worktree> {
        self.worktrees
            .values()
            .filter(|value| store_parent_matches(value.workspace_id.as_str(), id.as_str()))
            .cloned()
            .collect()
    }
}

impl<Request: Clone> MemoryState<Request> {
    // formal: open — Prove the parent presence and complete retained child projections.
    pub fn sandbox_hierarchy(&self, sandbox_id: &SandboxId) -> Option<SandboxHierarchyRecord<Request>> {
        let sandbox = self.get_sandbox(sandbox_id)?;
        let id = sandbox_id.as_str();
        Some(SandboxHierarchyRecord {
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
