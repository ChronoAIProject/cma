use super::*;
use axum::{
    Extension, Json,
    extract::{Request, State},
    http::{HeaderMap, Method, Uri},
    response::{IntoResponse, Response},
};
use cma_conversation_service::{
    call_failure::{CallFailure, CapacityKind, relay_failure_detail, relay_failure_response},
    relay_maintenance::{self, MaintenanceHost},
};
use layer2_core::sandbox::{
    RetainedRuntimeHydrator, RuntimeBinding, Sandbox,
    store::{AgentStore, SandboxStore},
};
use layer3_adapter::agent_sandbox::{
    RuntimeCapacityFailure, RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass,
};
use layer3_adapter::{
    AdapterError, RuntimeHandle,
    hosted::HostedControlTransport,
    owner_control::{OwnerControlRoute, OwnerControlRouter, agent_target},
    wire::{RequestFrame, ResponseFrame},
};
use std::collections::BTreeMap;
use tokio::time::Instant;

type Controls = Vec<(Arc<OwnerControlRoute>, Arc<dyn HostedControlTransport>)>;
type Call = relay_maintenance::Call<RuntimeHandle, RequestFrame>;

pub(super) struct Maintenance {
    store: Arc<crate::store::MongoSandboxStore>,
    hydrator: Arc<dyn RetainedRuntimeHydrator>,
    transports: BTreeMap<String, Arc<dyn HostedControlTransport>>,
}

impl Relay {
    pub(crate) fn install_controls(
        self: &Arc<Self>,
        store: Arc<crate::store::MongoSandboxStore>,
        hydrator: Arc<dyn RetainedRuntimeHydrator>,
        controls: Controls,
    ) {
        let transports = controls
            .iter()
            .map(|(route, transport)| (route.name.clone(), transport.clone()))
            .collect();
        assert!(
            self.maintenance
                .set(Maintenance {
                    store,
                    hydrator,
                    transports
                })
                .is_ok(),
            "maintenance relay installed twice"
        );
        for (route, _) in controls {
            route.install(self.clone());
        }
    }

    pub(super) async fn control_destination(&self, id: &AgentId) -> Result<Destination, ()> {
        relay_maintenance::control_destination(self, id).await
    }

    pub(super) async fn ingress_destination(
        &self,
        id: &AgentId,
        settings_deadline: Option<Instant>,
    ) -> Result<Destination, Refusal> {
        relay_maintenance::ingress_destination(self, id, settings_deadline).await
    }
}

impl MaintenanceHost for Relay {
    type Error = AdapterError;
    type Handle = RuntimeHandle;
    type RequestFrame = RequestFrame;
    type ResponseFrame = ResponseFrame;
    type Hydrator = dyn RetainedRuntimeHydrator;
    type Transport = dyn HostedControlTransport;

    fn coordinator(&self) -> &Arc<OwnershipCoordinator> {
        &self.coordinator
    }

    fn stores(&self) -> Option<(&dyn AgentStore, &dyn SandboxStore)> {
        let store = self.maintenance.get()?.store.as_ref();
        Some((store, store))
    }

    fn services(&self, transport: &str) -> Option<(&Self::Hydrator, &Self::Transport)> {
        let maintenance = self.maintenance.get()?;
        let transport = maintenance.transports.get(transport)?;
        Some((maintenance.hydrator.as_ref(), transport.as_ref()))
    }

    fn client(&self) -> &reqwest::Client {
        &self.client
    }

    fn prefix(&self) -> &'static str {
        PREFIX
    }

    fn request_limit(&self) -> usize {
        crate::REQUEST_BODY_LIMIT_BYTES
    }

    fn acquire_control(&self) -> Result<capacity::Permit, ()> {
        self.acquire(capacity::Class::Control)
    }

    async fn destination(&self, id: &AgentId) -> Result<Destination, Refusal> {
        Relay::destination(self, id).await
    }

    async fn read_owner(
        &self,
        id: &AgentId,
    ) -> Result<(Instant, Membership, OwnershipLease), Refusal> {
        Relay::read_owner(self, id, None).await
    }

    async fn destination_for_owner(
        &self,
        id: &AgentId,
        owner: OwnershipLease,
        membership: Membership,
        started: Instant,
    ) -> Result<Destination, Refusal> {
        Relay::destination_for_owner(self, id, owner, membership, started, None).await
    }

    async fn invite(
        &self,
        destination: Destination,
        request: Request,
        deadline: Instant,
    ) -> Result<reqwest::Response, forward::Failure> {
        forward::send(
            &self.peer_transport(),
            destination,
            &request,
            &[],
            None,
            deadline,
            None,
        )
        .await
    }

    fn sign_control(
        &self,
        token: &OwnershipToken,
        uri: &Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()> {
        self.authentication.signed_headers(
            &self.coordinator.instance_id,
            token,
            &Method::POST,
            uri,
            headers,
            body,
        )
    }

    async fn hydrate(
        &self,
        hydrator: &Self::Hydrator,
        sandbox: &Sandbox,
        binding: &RuntimeBinding,
    ) -> Result<(), AdapterError> {
        hydrator.hydrate(sandbox, binding).await
    }

    async fn exchange(
        &self,
        transport: &Self::Transport,
        handle: &RuntimeHandle,
        request: RequestFrame,
    ) -> Result<ResponseFrame, AdapterError> {
        transport.exchange(handle, request).await
    }

    fn handle_str(handle: &RuntimeHandle) -> &str {
        handle.as_str()
    }

    fn agent_target(request: &RequestFrame) -> Option<&str> {
        agent_target(request)
    }

    fn runtime_capacity(kind: CapacityKind) -> AdapterError {
        runtime_capacity_error(kind, RuntimeWorkloadClass::Control)
    }

    fn control_unavailable(reason: Refusal) -> Response {
        control_unavailable(reason)
    }

    fn call_failure_response(error: AdapterError, reason: Refusal) -> Response {
        call_failure_response(error, reason)
    }
}

#[async_trait::async_trait]
impl OwnerControlRouter for Relay {
    async fn route(
        &self,
        transport: &str,
        handle: &RuntimeHandle,
        request: &RequestFrame,
    ) -> Option<layer3_adapter::Result<ResponseFrame>> {
        let id = AgentId(agent_target(request)?.into());
        match relay_maintenance::check_lineage(self, &id, handle).await {
            Ok(None) => None,
            Ok(Some(_)) => Some(
                relay_maintenance::control_call(self, transport, handle, request, &id)
                    .await
                    .map_err(|error| into_adapter(error, "Agent owner control unavailable")),
            ),
            Err(()) => Some(Err(unavailable())),
        }
    }
}

pub(super) async fn serve(
    State(relay): State<Arc<Relay>>,
    Extension(_peer): Extension<http::VerifiedPeer>,
    Json(call): Json<Call>,
) -> Response {
    relay_maintenance::serve(relay.as_ref(), call).await
}

pub(super) fn control_unavailable(reason: Refusal) -> Response {
    (Extension(reason), http::unavailable()).into_response()
}

fn unavailable() -> layer3_adapter::AdapterError {
    layer3_adapter::AdapterError::Unavailable("Agent owner control unavailable".into())
}

pub(super) fn into_adapter(
    failure: CallFailure<layer3_adapter::AdapterError>,
    detail: &str,
) -> layer3_adapter::AdapterError {
    match relay_failure_detail(failure, detail) {
        Ok(unavailable) => layer3_adapter::AdapterError::Unavailable(unavailable.into()),
        Err(error) => error,
    }
}

pub(super) fn runtime_capacity_error(
    kind: CapacityKind,
    class: RuntimeWorkloadClass,
) -> layer3_adapter::AdapterError {
    RuntimeCapacityFailure {
        kind: match kind {
            CapacityKind::Request => RuntimePermitKind::Request,
            CapacityKind::Stream => RuntimePermitKind::Stream,
        },
        class,
        reason: RuntimeCapacityReason::Exhausted,
    }
    .into()
}

pub(super) fn call_failure_response(
    error: layer3_adapter::AdapterError,
    reason: Refusal,
) -> Response {
    use layer1_public::rest::HttpProblem;
    let capacity = match error {
        layer3_adapter::AdapterError::RuntimeCapacity(failure) => Some(match failure.kind {
            RuntimePermitKind::Request => CapacityKind::Request,
            RuntimePermitKind::Stream => CapacityKind::Stream,
        }),
        _ => None,
    };
    match relay_failure_response(capacity, reason) {
        Ok(CapacityKind::Stream) => HttpProblem::RuntimeStreamCapacityExhausted.into_response(),
        Ok(CapacityKind::Request) => HttpProblem::RuntimeRequestCapacityExhausted.into_response(),
        Err(refusal) => control_unavailable(refusal),
    }
}
