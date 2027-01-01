//! Expose the original observer through the lower read boundary.
use super::*;
use crate::sandbox::{
    agent_observation_port::{
        ObservationMemoUpdate, ObservationOutput, ObservationPageLoad, ObservationReads,
        ObservationSourcePage,
    },
    store::SandboxStoreError,
    Agent,
};

#[async_trait::async_trait]
impl ObservationReads for AgentObservationService {
    fn routed_agent(&self) -> Option<AgentId> {
        observation_agent()
    }

    fn durable_read_fallback(&self) -> bool {
        durable_read_fallback()
    }

    fn subscribe(
        self: Arc<Self>,
        authorization: AgentEventStreamAuthorization,
    ) -> Result<AgentObservationSubscription, AgentReadError> {
        AgentObservationService::subscribe(&self, authorization)
    }

    async fn fresh(
        &self,
        authorization: &AgentEventStreamAuthorization,
    ) -> Result<ResourceAccessSnapshot, AgentReadError> {
        AgentObservationService::fresh(self, authorization).await
    }

    async fn command(
        &self,
        authorization: &AgentEventStreamAuthorization,
        response: &crate::ids::AgentResponseId,
    ) -> Result<Arc<ObservedCommand>, AgentReadError> {
        AgentObservationService::command(self, authorization, response).await
    }

    async fn source_page<'a>(
        &'a self,
        agent: &'a Agent,
        coordinates: (u64, u64, u16, bool),
        load: Box<dyn FnOnce() -> ObservationPageLoad<'a> + Send + 'a>,
    ) -> Result<ObservationSourcePage, SandboxStoreError> {
        AgentObservationService::source_page(self, agent, coordinates, load).await
    }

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

    fn memoize_fold(
        &self,
        type_name: &'static str,
        fingerprint: [u8; 32],
        update: ObservationMemoUpdate<'_>,
    ) {
        AgentObservationService::memoize_fold(self, type_name, fingerprint, update);
    }
}
