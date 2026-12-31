use super::*;
use axum::{
    extract::{Path, RawQuery, State},
    http::{HeaderMap, Method, Uri},
    response::Response,
    Extension,
};
use cma_conversation_service::{
    relay_live::{self, LiveDestination, LiveRelayHost},
    relay_live_policy::LIVE_CONTROL,
};
use layer2_core::sandbox::AgentLiveSource;
use std::future::Future;

pub(crate) use relay_live::admitted_observation;

#[cfg(test)]
pub(super) use cma_conversation_service::relay_live_policy::LiveExit;

impl LiveRelayHost for Relay {
    fn coordinator(&self) -> &Arc<OwnershipCoordinator> {
        &self.coordinator
    }

    fn updates(&self) -> &Weak<DurableAgentUpdateRecorder> {
        &self.updates
    }

    fn client(&self) -> &reqwest::Client {
        &self.client
    }

    fn acquire_observer(&self) -> Result<capacity::Permit, ()> {
        self.acquire(capacity::Class::Observer)
    }

    fn spawn_live(&self, task: impl Future<Output = ()> + Send + 'static) -> bool {
        self.generation_tasks.spawn(task)
    }

    async fn destination(&self, id: &AgentId) -> Result<LiveDestination, Refusal> {
        Relay::destination(self, id).await.map(live_destination)
    }

    fn signed_live_request(&self, token: &OwnershipToken) -> Option<(Uri, HeaderMap)> {
        let uri = format!("{PREFIX}/live/{}?{LIVE_CONTROL}", token.agent_id)
            .parse::<Uri>()
            .ok()?;
        let headers = self
            .authentication
            .signed_headers(
                &self.coordinator.instance_id,
                token,
                &Method::GET,
                &uri,
                HeaderMap::new(),
                &[],
            )
            .ok()?;
        Some((uri, headers))
    }

    fn peer_live_request_id(&self, headers: &HeaderMap) -> Option<uuid::Uuid> {
        relay_diagnostics::peer_live_request_id(headers)
    }

    fn unavailable(&self) -> Response {
        http::unavailable()
    }
}

fn live_destination(destination: Destination) -> LiveDestination {
    let Destination {
        member,
        token,
        authority,
    } = destination;
    LiveDestination {
        member,
        token,
        authority,
    }
}

impl Relay {
    pub(crate) fn live_source(self: &Arc<Self>) -> Arc<dyn AgentLiveSource> {
        relay_live::live_source(self.clone())
    }

    #[cfg(test)]
    pub(super) fn subscribe(
        self: &Arc<Self>,
        id: &AgentId,
    ) -> Option<layer2_core::sandbox::AgentLiveSubscription> {
        self.live_source().subscribe(id)
    }

    #[cfg(test)]
    pub(super) async fn follow_remote(
        &self,
        destination: Destination,
        publisher: &layer2_core::sandbox::AgentLivePublisher,
        admission: &mut relay_live::LiveAdmission,
    ) -> LiveExit {
        relay_live::follow_remote(self, live_destination(destination), publisher, admission).await
    }
}

pub(super) async fn serve(
    State(relay): State<Arc<Relay>>,
    Path(agent): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    Extension(_peer): Extension<http::VerifiedPeer>,
) -> Response {
    relay_live::serve(relay.as_ref(), agent, query, headers).await
}
