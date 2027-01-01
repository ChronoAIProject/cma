//! Passive values kept by the conversation recorder and its durable reader.

use cma_types::AgentId;

/// An unsuccessful conversation recording or restoration.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AgentConversationError {
    #[error("agent not found")]
    NotFound,
    #[error("agent runtime generation is stale")]
    StaleGeneration,
    #[error("agent is not in a valid conversation state: {0}")]
    InvalidState(&'static str),
    #[error("agent conversation data is not usable: {0}")]
    Corrupt(String),
    #[error("agent conversation data is not usable: runtime output receipt is not contiguous with its conversation")]
    ReopenOutputDiscontinuity,
    #[error("agent conversation log capacity exceeded")]
    CapacityExceeded,
    #[error("agent conversation store is unavailable: {0}")]
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentLiveMessageIdentity {
    pub generation: u64,
    pub turn: u64,
    pub source: Option<String>,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingAgentUpdate {
    pub id: String,
    pub fingerprint: String,
    pub native_conversation_id: String,
    pub runtime_generation: u64,
    pub active_turn: Option<u64>,
    pub after_seq: u64,
    pub may_have_committed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuietOutputBuffer<Source, Instant> {
    pub sources: Vec<Source>,
    pub agent_id: AgentId,
    pub generation: u64,
    pub deadline: Instant,
    pub max_frames: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputState<Source, Instant> {
    pub buffer: Option<QuietOutputBuffer<Source, Instant>>,
    pub committed_at: Option<Instant>,
}
