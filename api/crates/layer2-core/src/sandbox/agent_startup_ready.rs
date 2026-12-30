use crate::ids::AgentId;

/// Verified outcome of opening the original Agent and its Worktree.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentStartupReady {
    pub agent_id: AgentId,
    pub effect_key: String,
    pub open_request_sha256: String,
    pub authority_fence: u64,
    pub runtime_generation: u64,
    pub conversation_id: String,
    pub worktree_path: String,
    pub worktree_branch: String,
    pub worktree_base_commit: String,
}
