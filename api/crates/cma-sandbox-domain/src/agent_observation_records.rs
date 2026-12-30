use crate::agent_read_records::AgentTurnUsage;
use crate::agent_runtime_metadata::AgentRuntimeMetadata;
use crate::task_acceptance_records::TaskAcceptance;
use serde::{Deserialize, Serialize};

/// A cumulative checkpoint survives runtime replacement and context compaction.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentUsageCheckpoint {
    pub conversation_id: String,
    pub source_turn: String,
    pub source_input: u64,
    pub source_output: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub context_used: u64,
    pub context_window: Option<u64>,
    pub current_turn: Option<AgentTurnUsage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentObservations {
    pub metadata: AgentRuntimeMetadata,
    pub usage: Option<AgentUsageCheckpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_acceptance: Option<TaskAcceptance>,
}

impl AgentObservations {
    // formal: open — Prove exact absence of retained metadata, usage and task observations.
    pub fn is_empty(&self) -> bool {
        self.metadata == AgentRuntimeMetadata::default()
            && self.usage.is_none()
            && self.task_acceptance.is_none()
    }
}
