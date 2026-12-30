use super::{AgentSlot, ConversationId, WorktreeTarget};
use crate::wire::FencedRequest;
use crate::{AgentSkill, HomeFile, HomeSymlink};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct AgentResourcePlan {
    pub agent_id: AgentSlot,
    pub worktree: WorktreeTarget,
    pub base: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub files: Vec<HomeFile>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub symlinks: Vec<HomeSymlink>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub skills: Vec<AgentSkill>,
}

impl fmt::Debug for AgentResourcePlan {
    // formal: blocked — Render the Agent slot and worktree as the resource plan diagnostic. | formatting | std::fmt owns debug-struct formatting and writes. | v4::wire_diagnostics_preserve_retained_fields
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
    // formal: blocked — Render the fixed process plan diagnostic. | formatting | std::fmt owns debug-struct formatting and writes. | v4::wire_diagnostics_preserve_retained_fields
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AgentProcessPlan")
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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
    pub resources: PreparedAgentResources,
    pub conversation_id: ConversationId,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReadOpenAgentNoticePayload {
    pub rt_op_id: String,
    pub slot: AgentSlot,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ReadOpenAgentNoticeReceipt {
    pub rt_op_id: String,
    pub notice: Option<OpenAgentSignInNotice>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct OpenAgentSignInNotice {
    pub url: String,
    pub code: Option<String>,
    pub message: Option<String>,
}

impl fmt::Debug for OpenAgentSignInNotice {
    // formal: blocked — Render the fixed sign-in notice diagnostic. | formatting | std::fmt owns debug-struct formatting and writes. | v4::wire_diagnostics_preserve_retained_fields
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OpenAgentSignInNotice")
            .finish_non_exhaustive()
    }
}

pub type OpenAgentCompleteRequest = FencedRequest<OpenAgentCompletePayload>;
pub type ReadOpenAgentNoticeRequest = FencedRequest<ReadOpenAgentNoticePayload>;

use super::FencedReceipt;

pub type OpenAgentCompleteResponse = FencedReceipt<OpenAgentCompleteReceipt>;
pub type ReadOpenAgentNoticeResponse = FencedReceipt<ReadOpenAgentNoticeReceipt>;
