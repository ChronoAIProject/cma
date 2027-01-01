use cma_types::AgentId;
use serde::{Deserialize, Serialize};

use crate::agent::Agent;
use crate::sandbox::Sandbox;
use crate::status::SandboxStatus;
use crate::store::PageRequest;
use crate::workspace::Workspace;
use crate::worktree::Worktree;

use super::hierarchy_selection::hierarchy_status_matches;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerSandboxQuery {
    pub status: Option<SandboxStatus>,
    /// Exclude terminal history before pagination; historical inventory remains the default.
    pub exclude_retired: bool,
    pub page: PageRequest,
}

impl OwnerSandboxQuery {
    // formal: core — Apply the query's status and retirement fields to the selected Sandbox. | hierarchy_status_rule
    pub fn matches_status(&self, status: SandboxStatus) -> bool {
        hierarchy_status_matches(status, self.status, self.exclude_retired)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HierarchyCounts {
    pub workspaces: u64,
    pub worktrees: u64,
    pub agents: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxInventoryRecord<Request> {
    pub sandbox: Sandbox<Request>,
    pub counts: HierarchyCounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxHierarchyRecord<Request, A = Agent> {
    pub credential_renewal_requires_approval: bool,
    pub credential_renewal_agent_id: Option<AgentId>,
    pub sandbox: Sandbox<Request>,
    pub workspaces: Vec<Workspace>,
    pub worktrees: Vec<Worktree>,
    pub agents: Vec<A>,
}
