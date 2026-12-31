//! Persisted deployment-wide admission for automatic title calls and backfill.
use cma_conversation_service::title_service::AgentTitleServiceError;

#[async_trait::async_trait]
pub(crate) trait TitleBudget: Send + Sync {
    async fn admit(&self) -> Result<bool, AgentTitleServiceError>;
}
#[async_trait::async_trait]
impl TitleBudget for crate::store::request_limits::MongoRequestLimits {
    async fn admit(&self) -> Result<bool, AgentTitleServiceError> {
        self.check("background:agent-titles", 6)
            .await
            .map(|retry| retry.is_none())
            .map_err(|_| AgentTitleServiceError::GenerationUnavailable)
    }
}
