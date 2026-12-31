//! Advisory reconnect pacing; this port cannot authorize runtime effects.
use layer2_core::AgentId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvisoryDecision {
    Proceed,
    Hold,
    Unavailable,
}

#[async_trait::async_trait]
pub trait OwnershipRetryHints: Send + Sync {
    async fn preflight(&self, id: &AgentId) -> AdvisoryDecision;
}
