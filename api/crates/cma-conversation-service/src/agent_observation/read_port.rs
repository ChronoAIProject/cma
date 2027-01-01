//! Expose the original observer through the lower read boundary.
use super::*;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};

#[async_trait::async_trait]
impl ObservationReads for AgentObservationService {
    // formal: no decision — Return the read scope’s original routed Agent, if any.
    fn routed_agent(&self) -> Option<AgentId> {
        observation_agent()
    }

    // formal: no decision — Return the current durable-read scope flag.
    fn durable_read_fallback(&self) -> bool {
        durable_read_fallback()
    }

    // formal: no decision — Forward the original stream authorization to the Observer subscription.
    fn subscribe(
        self: Arc<Self>,
        authorization: AgentEventStreamAuthorization,
    ) -> Result<AgentObservationSubscription, AgentReadError> {
        AgentObservationService::subscribe(&self, authorization)
    }

    // formal: no decision — Forward the original stream authorization and the returned snapshot or error.
    async fn fresh(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<ResourceAccessSnapshot, AgentReadError> {
        AgentObservationService::fresh(self, authorization).await
    }

    // formal: no decision — Forward the original stream authorization and response ID, and return the result.
    async fn command(
        &self,
        authorization: &AgentEventStreamAuthorization,
        response: &layer2_core::ids::AgentResponseId,
    ) -> Result<Arc<ObservedCommand>, AgentReadError> {
        AgentObservationService::command(self, authorization, response).await
    }

    // formal: no decision — Forward the original Agent, coordinates and one-shot loader, and return the result.
    async fn source_page<'a>(
        &'a self,
        agent: &'a Agent,
        coordinates: (u64, u64, u16, bool),
        load: Box<dyn FnOnce() -> ObservationPageLoad<'a> + Send + 'a>,
    ) -> Result<ObservationSourcePage, SandboxStoreError> {
        AgentObservationService::source_page(self, agent, coordinates, load).await
    }

    // formal: no decision — Box the original returned flight, retaining its guard, and pass through absence or error.
    async fn output_flight<'a>(
        &'a self,
        agent: &Agent,
        turn: Option<u64>,
        opening: bool,
    ) -> Result<Option<Box<dyn ObservationOutput + 'a>>, SandboxStoreError> {
        Ok(
            AgentObservationService::output_flight(self, agent, turn, opening)
                .await?
                .map(|flight| Box::new(flight) as Box<dyn ObservationOutput + 'a>),
        )
    }

    // formal: no decision — Forward the original type, fingerprint and update to the Observer cache.
    fn memoize_fold(
        &self,
        type_name: &'static str,
        fingerprint: [u8; 32],
        update: ObservationMemoUpdate<'_>,
    ) {
        AgentObservationService::memoize_fold(self, type_name, fingerprint, update);
    }
}
