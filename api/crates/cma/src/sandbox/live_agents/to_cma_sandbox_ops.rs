//! Definitions that move to `cma-sandbox-ops`.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveAgentAttachment {
    pub(super) agent_id: AgentId,
    pub(super) conversation_id: String,
    pub(super) runtime_generation: u64,
    pub(super) authority_fence: u64,
    pub(super) nonce: u64,
    pub(super) inserted: bool,
}
