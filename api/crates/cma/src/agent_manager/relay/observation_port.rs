use super::*;
use crate::store::agent_observation::{MongoAgentObservation, ObservationDestinationError};
use axum::{
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    middleware::Next,
    response::Response,
};
use cma_conversation_service::agent_command_service::{AgentCommandService, CommandAdmissionError};
use cma_conversation_service::{
    observation_admission as admission,
    observation_custody_policy::{ObservationLookupError, ObservationRead},
    relay_observation::{
        self, ObservationDestination, ObservationHost, ObservationPeer, ObservationStore,
    },
};
use layer1_public::responses::v2;
use layer2_core::{
    agent_ownership::OwnershipError,
    sandbox::{AgentReadError, AgentReadService},
};

#[cfg(test)]
use axum::body::Body;
#[cfg(test)]
use relay_observation::agent;

pub(super) type Observation = relay_observation::Observation<MongoAgentObservation>;
pub(super) use relay_observation::eligible;

impl Relay {
    #[cfg(test)]
    pub(crate) fn enable_observation_open_trace(&self) {
        self.observation_open_trace.get_or_init(|| None);
    }

    pub(crate) fn install_observation_policy(&self, policy: Arc<cma_runtime_policy::SnapshotCell>) {
        self.observation_open_trace.get_or_init(|| Some(policy));
    }

    pub(crate) fn install_observation(
        &self,
        store: Arc<MongoAgentObservation>,
        reads: Arc<AgentReadService>,
        commands: Option<Arc<AgentCommandService>>,
    ) -> Result<(), String> {
        let client = cma_kit_http::outgoing::no_redirect_client()
            .connect_timeout(Duration::from_secs(2))
            .read_timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .map_err(|_| "observation relay client unavailable")?;
        self.observation
            .set(Observation::new(store, reads, commands, client))
            .map_err(|_| "observation already installed".into())
    }
}

impl ObservationStore for MongoAgentObservation {
    async fn lookup(
        &self,
        id: &AgentId,
        created_at: &str,
        source: ObservationRead,
    ) -> Result<ObservationDestination, ObservationLookupError> {
        let result = match source {
            ObservationRead::Public => self.destination(id, created_at).await,
            ObservationRead::Peer => self.peer_destination(id, created_at).await,
        };
        result
            .map(|destination| ObservationDestination {
                member: destination.member,
                authority: destination.authority,
                reselected: destination.reselected,
            })
            .map_err(|error| match error {
                ObservationDestinationError::MemberUnavailable => {
                    ObservationLookupError::MemberUnavailable
                }
                ObservationDestinationError::Dependency(_) => ObservationLookupError::Dependency,
            })
    }
}

impl ObservationHost for Relay {
    type Store = MongoAgentObservation;
    type StreamContract = layer1_public::stream_telemetry::Contract;

    fn observation(&self) -> Option<&Observation> {
        self.observation.get()
    }

    fn instance(&self) -> &str {
        &self.coordinator.instance_id
    }

    fn ready(&self) -> bool {
        self.coordinator.is_ready()
    }

    fn trace_enabled(&self) -> bool {
        self.observation_open_trace.get().is_some_and(|policy| {
            policy.as_deref().is_none_or(|policy| {
                crate::runtime_policy::enabled(
                    policy,
                    cma_runtime_policy::RuntimeSwitchKey::ObservationOpenTrace,
                )
            })
        })
    }

    fn body_budget(&self) -> &Arc<Semaphore> {
        &self.body_budget
    }

    fn body_limit(&self) -> usize {
        crate::REQUEST_BODY_LIMIT_BYTES
    }

    fn acquire_observer(&self) -> Result<capacity::Permit, ()> {
        self.acquire(capacity::Class::Observer)
    }

    fn verify_peer(
        &self,
        raw: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<ObservationPeer, ()> {
        self.authentication
            .verify(raw, method, uri, headers, body)
            .map(|proof| ObservationPeer {
                sender: proof.sender,
                owner: proof.owner,
            })
    }

    async fn verify_peer_sender(&self, sender: &str) -> Result<bool, OwnershipError> {
        Relay::verify_peer_sender(self, sender).await
    }

    fn sign_peer(
        &self,
        token: &OwnershipToken,
        method: &Method,
        uri: &Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()> {
        self.authentication.signed_headers(
            &self.coordinator.instance_id,
            token,
            method,
            uri,
            headers,
            body,
        )
    }

    fn request_id(headers: &HeaderMap) -> Option<&str> {
        layer1_public::rest::request_id_from_headers(headers)
    }

    fn credential(request: &Request) -> Option<&str> {
        request
            .extensions()
            .get::<layer1_public::DelegatedCredential>()
            .map(layer1_public::DelegatedCredential::value)
    }

    fn validate_response_read_query(uri: &Uri, headers: &HeaderMap) -> Result<(), Box<Response>> {
        v2::validate_response_read_query(uri, headers)
    }

    fn response_read_status_error(error: CommandAdmissionError) -> Response {
        v2::response_read_status_error(error)
    }

    fn response_read_authorization_error(error: AgentReadError) -> Response {
        v2::response_read_authorization_error(error)
    }

    fn authentication_required() -> Response {
        v2::authentication_required()
    }

    fn unavailable() -> Response {
        http::unavailable()
    }

    fn hidden_read() -> Response {
        public_access::refusal(StatusCode::NOT_FOUND.into())
    }

    fn observer_refused() -> Response {
        capacity::refused(true)
    }

    fn retain(response: Response, permit: capacity::Permit) -> Response {
        http::retain(response, permit)
    }

    fn drain() -> Option<tokio::sync::watch::Receiver<bool>> {
        layer1_public::request_custody::drain()
    }

    fn stream_contract(kind: admission::ContractKind) -> Self::StreamContract {
        stream_contract(kind)
    }
}

pub(super) async fn route(relay: &Relay, request: Request, next: Next) -> Response {
    relay_observation::route(relay, request, next).await
}

fn stream_contract(kind: admission::ContractKind) -> layer1_public::stream_telemetry::Contract {
    use layer1_public::stream_telemetry::{Contract, ContractKind};
    Contract::new(match kind {
        admission::ContractKind::Agui => ContractKind::Agui,
        admission::ContractKind::ResponsesV2 => ContractKind::ResponsesV2,
    })
}

#[cfg(test)]
#[path = "observation_tests.rs"]
mod tests;
