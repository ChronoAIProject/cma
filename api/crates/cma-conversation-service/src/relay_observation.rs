//! Share read custody through the authenticated peer transport. Read epochs
//! never enter native effect authorization or acquire a runtime.

use crate::{
    body_intake,
    ingress::{self, RELAY_PROOF_HEADER as PROOF},
    observation_admission as admission, observation_control as control,
    observation_custody_policy::{
        observation_capacity, observation_control_fallback, observation_delivery, observation_durable_problem,
        observation_lookup, observation_owner_envelope, observation_peer_owner,
        observation_peer_problem, observation_public_replay, observation_read_source, observation_remote_fallback,
        observation_single_proof, ObservationCapacity, ObservationDelivery, ObservationFallback,
        ObservationLookup, ObservationLookupError, ObservationPublicReplay, ObservationRead,
    },
    observation_route_policy::{
        observation_agent_id, observation_agent_source, observation_body_limit,
        observation_eligible, observation_personal_submit, observation_requires_caller,
        observation_resolved_agent, observation_snapshot_fallback, observation_specific_read_error,
        observation_thread_id, observation_transfer_authority, ObservationAgentSource,
        ObservationResolvedAgent,
    },
    observation_trace::{self as trace, Decision, OpenTrace},
    ownership::borrow_owner_stamp,
    relay_capacity::Permit,
    relay_live::LIVE_ADMISSION_DEADLINE,
    relay_live_policy::{live_peer_open, LivePeerOpen},
};
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{HeaderMap, Method, StatusCode, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use crate::agent_observation::{observation_scope, AgentObservationAuthority};
use layer2_core::{
    agent_ownership::{Member, OwnershipError, OwnershipToken},
    resource_access::CallerContext,
    sandbox::{
        agent_io::{AgentCommandService, CommandAdmissionError},
        AgentReadError, AgentReadService,
    },
    AgentId,
};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::sync::{watch, Semaphore};

pub struct Observation<S> {
    store: Arc<S>,
    reads: Arc<AgentReadService>,
    commands: Option<Arc<AgentCommandService>>,
    client: reqwest::Client,
}

impl<S> Observation<S> {
    // formal: no decision — Install the supplied read services, Store and transport.
    pub fn new(
        store: Arc<S>,
        reads: Arc<AgentReadService>,
        commands: Option<Arc<AgentCommandService>>,
        client: reqwest::Client,
    ) -> Self {
        Self {
            store,
            reads,
            commands,
            client,
        }
    }
}

pub struct ObservationDestination {
    pub member: Member,
    pub authority: Arc<AgentObservationAuthority>,
    pub reselected: bool,
}

pub struct ObservationPeer {
    pub sender: String,
    pub owner: OwnershipToken,
}

pub trait ObservationStore: Send + Sync {
    fn lookup(
        &self,
        id: &AgentId,
        created_at: &str,
        source: ObservationRead,
    ) -> impl Future<Output = Result<ObservationDestination, ObservationLookupError>> + Send;
}

pub trait ObservationHost: Sync {
    type Store: ObservationStore;
    type StreamContract: Clone + Send + Sync + 'static;

    fn observation(&self) -> Option<&Observation<Self::Store>>;
    fn instance(&self) -> &str;
    fn ready(&self) -> bool;
    fn trace_enabled(&self) -> bool;
    fn body_budget(&self) -> &Arc<Semaphore>;
    fn body_limit(&self) -> usize;
    fn acquire_observer(&self) -> Result<Permit, ()>;
    fn verify_peer(
        &self,
        raw: &str,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) -> Result<ObservationPeer, ()>;
    fn verify_peer_sender(
        &self,
        sender: &str,
    ) -> impl Future<Output = Result<bool, OwnershipError>> + Send;
    fn sign_peer(
        &self,
        token: &OwnershipToken,
        method: &Method,
        uri: &Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()>;

    fn request_id(headers: &HeaderMap) -> Option<&str>;
    fn credential(request: &Request) -> Option<&str>;
    fn validate_response_read_query(uri: &Uri, headers: &HeaderMap) -> Result<(), Box<Response>>;
    fn response_read_status_error(error: CommandAdmissionError) -> Response;
    fn response_read_authorization_error(error: AgentReadError) -> Response;
    fn authentication_required() -> Response;
    fn unavailable() -> Response;
    fn hidden_read() -> Response;
    fn observer_refused() -> Response;
    fn retain(response: Response, permit: Permit) -> Response;
    fn drain() -> Option<watch::Receiver<bool>>;
    fn stream_contract(kind: admission::ContractKind) -> Self::StreamContract;
}

// formal: core — Qualify the method, original route and installed credential kind. | observation_route_policy::observation_eligible
pub fn eligible(request: &Request) -> bool {
    let binding = request
        .extensions()
        .get::<CallerContext>()
        .is_some_and(|context| {
            context.credential_source == layer2_core::resource_access::CredentialSource::Binding
        });
    observation_eligible(
        request.method().as_str(),
        request.uri().path().as_bytes(),
        binding,
    )
}

// formal: core — Use the actual method, path bytes and presence of the original proof header. | observation_route_policy::observation_snapshot_fallback
fn public_response_snapshot(request: &Request) -> bool {
    observation_snapshot_fallback(
        request.method().as_str(),
        request.uri().path().as_bytes(),
        request.headers().get(PROOF).is_some(),
    )
}

// formal: core — Inspect the exact peer problem and preserve other response bytes. | observation_custody_policy::observation_durable_problem
async fn response_snapshot_fallback<H: ObservationHost>(
    response: Response,
    next: Next,
    request: Request,
) -> Response {
    let content_type = response.headers().get(axum::http::header::CONTENT_TYPE);
    if !observation_peer_problem(
        response.status().as_u16(),
        content_type.map(|value| value.as_bytes()),
    ) {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, 4096).await else {
        return H::unavailable();
    };
    let fallback = {
        let problem = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
        let code = problem
            .as_ref()
            .and_then(|value| value.get("code"))
            .and_then(|code| code.as_str());
        observation_durable_problem(code)
    };
    if fallback {
        // The public snapshot handler reauthorizes the same request and reads
        // durable history. This path creates no subscription or execution.
        return control::durable(next.run(request)).await;
    }
    Response::from_parts(parts, Body::from(bytes))
}

// formal: core — Decode only the selected Agent source and qualify the actual resulting ID bytes. | observation_route_policy::observation_agent_id
pub fn agent(request: &Request, body: &[u8]) -> Result<AgentId, ()> {
    let path = request.uri().path();
    let id = match observation_agent_source(request.method().as_str(), path.as_bytes()) {
        ObservationAgentSource::ResponsesBody => serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|body| {
                body.get("conversation")
                    .and_then(|value| {
                        value
                            .as_str()
                            .or_else(|| value.get("id").and_then(|id| id.as_str()))
                    })
                    .map(str::to_owned)
            }),
        ObservationAgentSource::AgentResponses => path
            .strip_prefix("/api/v2/agents/")
            .and_then(|tail| tail.strip_suffix("/responses"))
            .map(str::to_owned),
        ObservationAgentSource::AguiBody => serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|body| {
                body.get("threadId")
                    .and_then(|id| id.as_str())
                    .map(str::to_owned)
            }),
        ObservationAgentSource::AguiQuery => {
            let url = reqwest::Url::parse(&format!("http://read.invalid{}", request.uri()))
                .map_err(|_| ())?;
            let ids: Vec<_> = url
                .query_pairs()
                .filter(|(key, _)| key == "thread_id")
                .map(|(_, value)| value.into_owned())
                .collect();
            observation_thread_id(&ids).cloned()
        }
        ObservationAgentSource::AgentEvents => path
            .strip_prefix("/api/v2/agents/")
            .and_then(|tail| tail.strip_suffix("/events"))
            .map(str::to_owned),
    }
    .ok_or(())?;
    if !observation_agent_id(id.as_bytes()) {
        return Err(());
    }
    Ok(AgentId(id))
}

// formal: core — Select observation custody from the reserved observer, exact lookup and peer owner. | observation_custody_policy::observation_lookup
pub async fn route<H: ObservationHost>(relay: &H, request: Request, next: Next) -> Response {
    if observation_requires_caller(
        request.uri().path().as_bytes(),
        request.extensions().get::<CallerContext>().is_some(),
    ) {
        return H::authentication_required();
    }
    let mut trace = OpenTrace::from_request(
        relay.trace_enabled(),
        &request,
        relay.instance(),
        PROOF,
        H::request_id,
    );
    let Some(observation) = relay.observation() else {
        return trace::refuse(
            trace.as_ref(),
            Decision::ServiceMissing,
            None,
            None,
            H::unavailable,
        );
    };
    if !relay.ready() {
        return trace::refuse(
            trace.as_ref(),
            Decision::CoordinatorNotReady,
            None,
            None,
            H::unavailable,
        );
    }
    let limit = observation_body_limit(request.method().as_str(), relay.body_limit());
    let Ok(budget) = body_intake::reserve(relay.body_budget(), request.body(), limit) else {
        return trace::refuse(
            trace.as_ref(),
            Decision::BodyBudget,
            None,
            None,
            H::unavailable,
        );
    };
    let (parts, body) = request.into_parts();
    let Ok((bytes, _budget)) = body_intake::collect(body, budget).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let mut request = Request::from_parts(parts, Body::from(bytes.clone()));
    let snapshot_fallback = public_response_snapshot(&request);
    let control_fallback = observation_control_fallback(
        request.headers().get(PROOF).is_some(),
        || control::approval_reply(&request, &bytes),
    );
    let permit = match observation_capacity(relay.acquire_observer(), control_fallback) {
        ObservationCapacity::Reserved(permit) => permit,
        ObservationCapacity::Durable => return control::durable(next.run(request)).await,
        ObservationCapacity::Refuse => return H::observer_refused(),
    };
    let Some(context) = request.extensions().get::<CallerContext>() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let credential = H::credential(&request);
    let opening = request
        .extensions()
        .get::<layer2_core::account_deletion::OpeningAccountStanding>();
    let id = if let Some(tail) = request.uri().path().strip_prefix("/api/v2/responses/") {
        let Some(commands) = &observation.commands else {
            return trace::refuse(
                trace.as_ref(),
                Decision::CommandServiceMissing,
                None,
                None,
                H::unavailable,
            );
        };
        let id = layer2_core::ids::AgentResponseId(
            tail.split('/').next().unwrap_or_default().to_owned(),
        );
        if let Err(error) = H::validate_response_read_query(request.uri(), request.headers()) {
            return *error;
        }
        match crate::CommandStatusReader::new(&commands)
            .response_read_status(context, credential, &id, opening)
            .await
        {
            Ok(status) => status.receipt.agent_id,
            Err(error) => return H::response_read_status_error(error),
        }
    } else {
        match observation_resolved_agent(agent(&request, &bytes), request.uri().path().as_bytes()) {
            ObservationResolvedAgent::Agent(id) => id,
            ObservationResolvedAgent::PublicHandler => return next.run(request).await,
            ObservationResolvedAgent::Malformed => return StatusCode::BAD_REQUEST.into_response(),
        }
    };
    // A peer proof only selects read custody. The handler authorizes commands.
    let authorized = match observation
        .reads
        .authorize_event_stream_with_opening_standing(context, credential, &id, opening)
        .await
    {
        Ok(value) => value,
        Err(error)
            if observation_specific_read_error(
                request.method().as_str(),
                request.uri().path().as_bytes(),
            ) =>
        {
            return H::response_read_authorization_error(error);
        }
        Err(_) => return H::hidden_read(),
    };
    let Some(created) = authorized.incarnation().map(str::to_owned) else {
        return trace::refuse(
            trace.as_ref(),
            Decision::IncarnationMissing,
            None,
            None,
            H::unavailable,
        );
    };
    let peer = if let Some(raw) = request.headers().get(PROOF) {
        if !observation_single_proof(request.headers().get_all(PROOF).iter().count()) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(verified) = raw.to_str().ok().and_then(|raw| {
            relay
                .verify_peer(
                    raw,
                    request.method(),
                    request.uri(),
                    ingress::headers(&request),
                    &bytes,
                )
                .ok()
        }) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if let Some(trace) = &mut trace {
            trace.record_peer_verified();
        }
        Some(verified)
    } else {
        None
    };
    let source = observation_read_source(peer.as_ref());
    match observation_public_replay(
        source,
        || control::finite_agui_replay(&request),
        || {
            observation_personal_submit(
                request.method().as_str(),
                request.uri().path().as_bytes(),
                || authorized.is_personal_owner(),
            )
        },
    ) {
        ObservationPublicReplay::Finite => {
            request.extensions_mut().insert(authorized);
            return H::retain(control::durable(next.run(request)).await, permit);
        }
        ObservationPublicReplay::PersonalSubmit => {
            // The durable command ledger dispatches the submission to its execution owner.
            let response = control::durable(next.run(request)).await;
            if let Some(trace) = trace {
                trace.opened(&response, None);
            }
            return H::retain(response, permit);
        }
        ObservationPublicReplay::Observe => {}
    }
    let observed = tokio::time::timeout(
        Duration::from_secs(5),
        observation.store.lookup(&id, &created, source),
    )
    .await;
    let destination = match observation_lookup(observed, snapshot_fallback) {
        ObservationLookup::Destination(value) => value,
        ObservationLookup::Durable => {
            return H::retain(control::durable(next.run(request)).await, permit);
        }
        ObservationLookup::MemberUnavailable => {
            return trace::refuse(
                trace.as_ref(),
                Decision::ObservationMemberUnavailable,
                None,
                None,
                H::unavailable,
            );
        }
        ObservationLookup::Unavailable => {
            return trace::refuse(
                trace.as_ref(),
                Decision::DestinationUnavailable,
                None,
                None,
                H::unavailable,
            );
        }
        ObservationLookup::Deadline => {
            return trace::refuse(
                trace.as_ref(),
                Decision::DestinationDeadline,
                None,
                None,
                H::unavailable,
            );
        }
    };
    let token = wire_token(&destination);
    if destination.reselected {
        if let Some(trace) = trace.as_ref() {
            trace.reselected(&token);
        }
    }
    if let Some(verified) = &peer {
        let selected = borrow_owner_stamp(
            &token.agent_id.0,
            &token.instance_id,
            token.epoch,
            token.protocol,
        );
        let received = &verified.owner;
        let peer_stamp = borrow_owner_stamp(
            &received.agent_id.0,
            &received.instance_id,
            received.epoch,
            received.protocol,
        );
        if !observation_peer_owner(selected, peer_stamp, relay.instance()) {
            return trace::refuse(
                trace.as_ref(),
                Decision::PeerOwnerMismatch,
                Some(&token),
                Some(verified.owner.epoch),
                H::unavailable,
            );
        }
        match relay.verify_peer_sender(&verified.sender).await {
            Ok(true) => {}
            Ok(false) => return StatusCode::FORBIDDEN.into_response(),
            Err(_) => {
                return trace::refuse(
                    trace.as_ref(),
                    Decision::MembershipUnavailable,
                    Some(&token),
                    None,
                    H::unavailable,
                );
            }
        }
        request.headers_mut().remove(PROOF);
    }
    let delivery = observation_delivery(&token.instance_id, relay.instance(), source);
    if matches!(delivery, ObservationDelivery::Local) {
        // Only a verified peer may request the internal admission envelope.
        let requested = peer
            .as_ref()
            .map(|_| admission::requested(ingress::headers(&request)));
        let envelope = observation_owner_envelope(requested);
        request.headers_mut().remove(admission::HEADER);
        if observation_transfer_authority(
            request.method().as_str(),
            request.uri().path().as_bytes(),
        ) {
            request.extensions_mut().insert(authorized);
        }
        let response = async move {
            let _budget = _budget;
            let response = crate::relay_live::admitted_observation(
                id,
                observation_scope(destination.authority, next.run(request)),
            )
            .await;
            if let Some(trace) = trace {
                trace.opened(&response, Some(&token));
            }
            response
        };
        let response = if envelope {
            admission::acknowledge(H::drain(), response)
        } else {
            response.await
        };
        return H::retain(response, permit);
    }
    if matches!(delivery, ObservationDelivery::RefusePeer) {
        return trace::refuse(
            trace.as_ref(),
            Decision::PeerReachedNonowner,
            Some(&token),
            None,
            H::unavailable,
        );
    }
    let fallback_route = observation_remote_fallback(snapshot_fallback, control_fallback);
    if matches!(
        fallback_route,
        ObservationFallback::Snapshot | ObservationFallback::Control
    ) {
        let (parts, body) = request.into_parts();
        let fallback = Request::from_parts(parts.clone(), Body::from(bytes.clone()));
        let response = forward(
            relay,
            observation,
            destination,
            Request::from_parts(parts, body),
            &bytes,
            trace.as_ref(),
        )
        .await;
        if matches!(fallback_route, ObservationFallback::Snapshot) {
            return H::retain(
                response_snapshot_fallback::<H>(response, next, fallback).await,
                permit,
            );
        }
        let response = H::retain(response, permit);
        return control::remote_fallback(response, next, fallback, H::unavailable).await;
    }
    H::retain(
        forward(
            relay,
            observation,
            destination,
            request,
            &bytes,
            trace.as_ref(),
        )
        .await,
        permit,
    )
}

// This envelope is signed over the exact public read URI. It is never converted
// to native Authority; effect routes cannot replay a proof for this URI.
// formal: no decision — Project every wire ownership field from the read lease and protocol constant.
fn wire_token(destination: &ObservationDestination) -> OwnershipToken {
    let token = &destination.authority.token;
    OwnershipToken {
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
        agent_id: token.agent_id.clone(),
        instance_id: token.instance_id.clone(),
        epoch: token.epoch,
    }
}

// formal: core — Send with the original peer and preserve each transport outcome before decoding its response. | relay_live_policy::live_peer_open
async fn forward<H: ObservationHost>(
    relay: &H,
    observation: &Observation<H::Store>,
    destination: ObservationDestination,
    request: Request,
    body: &[u8],
    trace: Option<&OpenTrace>,
) -> Response {
    let mut headers = HeaderMap::new();
    for (name, value) in ingress::headers(&request) {
        if ingress::forwarded_header(name.as_str()) {
            headers.append(name, value.clone());
        }
    }
    // Negotiation is covered by the same proof as the exact caller and URI.
    headers.insert(admission::HEADER, admission::VERSION.parse().unwrap());
    let token = wire_token(&destination);
    let headers = match relay.sign_peer(&token, request.method(), request.uri(), headers, body) {
        Ok(value) => value,
        Err(_) => {
            return trace::refuse(
                trace,
                Decision::SigningFailed,
                Some(&token),
                None,
                H::unavailable,
            )
        }
    };
    let url = format!(
        "{}{}",
        destination.member.relay_address.trim_end_matches('/'),
        request
            .uri()
            .path_and_query()
            .map_or("/", |value| value.as_str())
    );
    let observed = tokio::time::timeout(
        LIVE_ADMISSION_DEADLINE,
        observation
            .client
            .request(request.method().clone(), url)
            .headers(headers)
            .body(body.to_vec())
            .send(),
    )
    .await;
    let response = match live_peer_open(observed) {
        LivePeerOpen::Response(value) => value,
        LivePeerOpen::Transport => {
            return trace::refuse(
                trace,
                Decision::PeerTransportFailed,
                Some(&token),
                None,
                H::unavailable,
            )
        }
        LivePeerOpen::Timeout => {
            return trace::refuse(
                trace,
                Decision::PeerAdmissionDeadline,
                Some(&token),
                None,
                H::unavailable,
            )
        }
    };
    // The peer has admitted capacity and custody. Cold replay now runs under
    // the existing read/transport bounds, outside the admission deadline.
    match admission::response_for_path(response, request.uri().path(), H::stream_contract).await {
        Ok(response) => {
            if let Some(trace) = trace {
                trace.forwarded(&response, &token);
            }
            response
        }
        Err(()) => trace::refuse(
            trace,
            Decision::AdmissionDecodeFailed,
            Some(&token),
            None,
            H::unavailable,
        ),
    }
}
