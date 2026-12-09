use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use super::{AgentSlot, ConversationId, FencedReceipt, FencedRequest, WorktreeTarget};
use crate::{AgentSkill, HomeFile, HomeSymlink};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResourcePlan {
    pub agent_id: AgentSlot,
    pub worktree: WorktreeTarget,
    pub base: String,
    #[serde(default)]
    pub files: Vec<HomeFile>,
    #[serde(default)]
    pub symlinks: Vec<HomeSymlink>,
    #[serde(default)]
    pub skills: Vec<AgentSkill>,
}

impl fmt::Debug for AgentResourcePlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentResourcePlan")
            .field("agent_id", &self.agent_id)
            .field("worktree", &self.worktree)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedAgentResources {
    pub agent_id: AgentSlot,
    pub worktree_path: String,
    pub branch: String,
    pub base_commit: String,
    pub home: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProcessPlan {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

impl fmt::Debug for AgentProcessPlan {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentProcessPlan")
            .finish_non_exhaustive()
    }
}

pub type OpenAgentCompleteRequest = FencedRequest<OpenAgentCompletePayload>;
pub type OpenAgentCompleteResponse = FencedReceipt<OpenAgentCompleteReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAgentCompletePayload {
    pub rt_op_id: String,
    pub resources: AgentResourcePlan,
    pub launch: AgentProcessPlan,
}

/// Opening a new agent succeeds only with a conversation identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAgentCompleteReceipt {
    pub rt_op_id: String,
    /// Exclusive provider startup wait measured for this fresh Open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_wait_ms: Option<u64>,
    pub resources: PreparedAgentResources,
    pub conversation_id: ConversationId,
}

pub type ReadOpenAgentNoticeRequest = FencedRequest<ReadOpenAgentNoticePayload>;
pub type ReadOpenAgentNoticeResponse = FencedReceipt<ReadOpenAgentNoticeReceipt>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadOpenAgentNoticePayload {
    pub rt_op_id: String,
    pub slot: AgentSlot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadOpenAgentNoticeReceipt {
    pub rt_op_id: String,
    pub notice: Option<OpenAgentSignInNotice>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenAgentSignInNotice {
    pub url: String,
    pub code: Option<String>,
    pub message: Option<String>,
}

impl fmt::Debug for OpenAgentSignInNotice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAgentSignInNotice")
            .finish_non_exhaustive()
    }
}
