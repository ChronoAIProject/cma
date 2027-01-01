use cma_types::AgentId;
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub enum AgentLiveFragmentKind {
    Message,
    Thought,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct AgentLiveFragment {
    pub agent_id: AgentId,
    pub runtime_generation: u64,
    pub turn_sequence: u64,
    pub after_seq: u64,
    pub message_id: String,
    pub kind: AgentLiveFragmentKind,
    pub delta: String,
}

impl std::fmt::Debug for AgentLiveFragment {
    // formal: no decision — Show every field, and only the length of the text.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentLiveFragment")
            .field("agent_id", &self.agent_id)
            .field("runtime_generation", &self.runtime_generation)
            .field("turn_sequence", &self.turn_sequence)
            .field("after_seq", &self.after_seq)
            .field("message_id", &self.message_id)
            .field("kind", &self.kind)
            .field("delta_bytes", &self.delta.len())
            .finish()
    }
}
