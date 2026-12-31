//! Persisted deployment-wide admission for automatic title calls and backfill.
use layer2_core::sandbox::AgentTitleServiceError;

#[async_trait::async_trait]
pub trait TitleBudget: Send + Sync {
    async fn admit(&self) -> Result<bool, AgentTitleServiceError>;
}
