//! Definitions that move to `cma-account`.

use super::*;

/// Durable personal Agent inventory without any runtime service dependency.
#[async_trait::async_trait]
pub trait PersonalAgentInventory: Send + Sync {
    async fn list(
        &self,
        caller: &Caller,
        query: &AgentListQuery,
        page: &PageRequest,
    ) -> Result<Page<AgentInventoryItem>, AgentReadError>;
}
