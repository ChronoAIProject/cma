use crate::{AgentId, SandboxId, WorkspaceId, WorktreeId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResourceTarget {
    Sandbox { sandbox_id: SandboxId },
    Workspace { workspace_id: WorkspaceId },
    Worktree { worktree_id: WorktreeId },
    Agent { agent_id: AgentId },
}
