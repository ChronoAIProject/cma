//! Advisory reconnect pacing; this port cannot authorize runtime effects.
use layer2_core::AgentId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdvisoryDecision {
    Proceed,
    Hold,
    Unavailable,
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HintWriteResult {
    Recorded,
    AlreadyPresent,
    Stale,
    Unavailable,
}

#[async_trait::async_trait]
pub(crate) trait OwnershipRetryHints: Send + Sync {
    async fn preflight(&self, id: &AgentId) -> AdvisoryDecision;
}
