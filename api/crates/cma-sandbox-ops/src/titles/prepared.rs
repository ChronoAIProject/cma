use super::*;

pub(super) struct Prepared {
    pub generator: HttpAgentTitleGenerator,
    pub request: AgentTitleGenerationRequest,
    pub frozen: reqwest::Request,
    pub permit: Option<crate::model_request_budget::RequestPermit>,
    pub deadline: tokio::time::Instant,
    pub request_digest: String,
}

#[async_trait]
impl PreparedAgentTitle for Prepared {
    // formal: blocked — String to str coercion borrows the retained request digest for the title port | public_budget_settlement_preserves_counts_and_error_order
    fn request_digest(&self) -> &str {
        &self.request_digest
    }
    // formal: no decision — Return fixed strategy label
    fn strategy(&self) -> &str {
        "automatic-title-v1"
    }
    // formal: blocked — Tokio Instant and async reqwest dispatch use title_dispatch_time before sending the frozen request | title_dispatch_time_rule
    async fn dispatch(
        self: Box<Self>,
    ) -> Result<AgentTitleGenerationResponse, AgentTitleGenerationError> {
        let remaining_nanos = self
            .deadline
            .checked_duration_since(tokio::time::Instant::now())
            .map(|remaining| remaining.as_nanos());
        if !crate::review_rules::title_dispatch_time(remaining_nanos) {
            return Err(AgentTitleGenerationError::unavailable());
        }
        // The request and permit are moved, never cloned or reconstructed after
        // a retained intent. Cancellation conservatively leaves the hold intact.
        tokio::time::timeout_at(self.deadline, async {
            let response = self
                .generator
                .client
                .execute(self.frozen)
                .await
                .map_err(|_| AgentTitleGenerationError::unavailable())?;
            self.generator
                .receive(&self.request, response, self.permit)
                .await
        })
        .await
        .map_err(|_| AgentTitleGenerationError::unavailable())?
    }
}
