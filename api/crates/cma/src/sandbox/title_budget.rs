pub(super) use cma_sandbox_ops::title_budget::TitleBudget;
use layer2_core::sandbox::AgentTitleServiceError;

#[async_trait::async_trait]
impl TitleBudget for crate::store::request_limits::MongoRequestLimits {
    async fn admit_title(&self) -> Result<bool, AgentTitleServiceError> {
        self.check("background:agent-titles", 6)
            .await
            .map(|retry| retry.is_none())
            .map_err(|_| AgentTitleServiceError::GenerationUnavailable)
    }
}
