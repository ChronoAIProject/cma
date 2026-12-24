//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentTarget {
    pub agent_id: AgentId,
    pub conversation_id: String,
    pub runtime_generation: u64,
}
