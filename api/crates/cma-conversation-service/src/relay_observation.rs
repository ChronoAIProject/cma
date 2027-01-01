//! Share read custody through the authenticated peer transport. Read epochs
//! never enter native effect authorization or acquire a runtime.
use super::*;
use crate::store::agent_observation::{MongoAgentObservation, ObservationDestination};
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{HeaderMap, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use layer1_public::responses::v2;
use layer2_core::{
    resource_access::CallerContext,
    sandbox::{agent_observation::observation_scope, AgentReadService},
};

pub(super) struct Observation {
    store: Arc<MongoAgentObservation>,
    reads: Arc<AgentReadService>,
    commands: Option<Arc<layer2_core::sandbox::agent_io::AgentCommandService>>,
    client: reqwest::Client,
}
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
        commands: Option<Arc<layer2_core::sandbox::agent_io::AgentCommandService>>,
    ) -> Result<(), String> {
        let client = cma_kit_http::outgoing::no_redirect_client()
            .connect_timeout(Duration::from_secs(2))
            .read_timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .map_err(|_| "observation relay client unavailable")?;
        self.observation
            .set(Observation {
                store,
                reads,
                commands,
                client,
            })
            .map_err(|_| "observation already installed".into())
    }
}

pub(super) fn eligible(request: &Request) -> bool {
    let path = request.uri().path();
    let response_read = path.strip_prefix("/api/v2/responses/").is_some_and(|tail| {
        let parts: Vec<_> = tail.split('/').collect();
        !parts[0].is_empty()
            && (parts.len() == 1 || (parts.len() == 2 && matches!(parts[1], "events" | "output")))
    });
    let response_submit = (path == "/api/v2/responses"
        || path
            .strip_prefix("/api/v2/agents/")
            .is_some_and(|tail| tail.ends_with("/responses") && tail.split('/').count() == 2))
        && !request
            .extensions()
            .get::<CallerContext>()
            .is_some_and(|context| {
                context.credential_source == layer2_core::resource_access::CredentialSource::Binding
            });
    (request.method() == Method::GET
        && (response_read
            || path == "/api/v1/agui/events"
            || path
                .strip_prefix("/api/v2/agents/")
                .is_some_and(|tail| tail.ends_with("/events") && tail.split('/').count() == 2)))
        || (request.method() == Method::POST && (path == "/api/v1/agui/run" || response_submit))
}

use cma_conversation_service::observation_admission as admission;
use cma_conversation_service::observation_control as control;
use cma_conversation_service::observation_trace as trace;
use trace::{Decision, OpenTrace};

fn public_response_snapshot(request: &Request) -> bool {
    request.method() == Method::GET
        && request.headers().get(PROOF).is_none()
        && request
            .uri()
            .path()
            .strip_prefix("/api/v2/responses/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'))
}

async fn response_snapshot_fallback(response: Response, next: Next, request: Request) -> Response {
    if response.status() != StatusCode::SERVICE_UNAVAILABLE
        || response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .is_none_or(|value| value != "application/problem+json")
    {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = to_bytes(body, 4096).await else {
        return http::unavailable();
    };
    if serde_json::from_slice::<serde_json::Value>(&bytes)
        .is_ok_and(|value| value["code"] == "agent_owner_unavailable")
    {
        // The public snapshot handler reauthorizes the same request and reads
        // durable history. This path creates no subscription or execution.
        return control::durable(next.run(request)).await;
    }
    Response::from_parts(parts, Body::from(bytes))
}

fn agent(request: &Request, body: &[u8]) -> Result<AgentId, ()> {
    let path = request.uri().path();
    let id = if path == "/api/v2/responses" {
        serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|body| {
                body.get("conversation")
                    .and_then(|value| {
                        value
                            .as_str()
                            .or_else(|| value.get("id").and_then(|id| id.as_str()))
                    })
                    .map(str::to_owned)
            })
    } else if request.method() == Method::POST && path.ends_with("/responses") {
        path.strip_prefix("/api/v2/agents/")
            .and_then(|tail| tail.strip_suffix("/responses"))
            .map(str::to_owned)
    } else if path == "/api/v1/agui/run" {
        serde_json::from_slice::<serde_json::Value>(body)
            .ok()
            .and_then(|value| {
                value
                    .get("threadId")
                    .and_then(|id| id.as_str())
                    .map(str::to_owned)
            })
    } else if path == "/api/v1/agui/events" {
        let url = reqwest::Url::parse(&format!("http://read.invalid{}", request.uri()))
            .map_err(|_| ())?;
        let ids: Vec<_> = url
            .query_pairs()
            .filter(|(key, _)| key == "thread_id")
            .map(|(_, value)| value.into_owned())
            .collect();
        (ids.len() == 1).then(|| ids[0].clone())
    } else {
        path.strip_prefix("/api/v2/agents/")
            .and_then(|tail| tail.strip_suffix("/events"))
            .map(str::to_owned)
    }
    .ok_or(())?;
    if id.is_empty()
        || id.len() > 256
        || !id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return Err(());
    }
    Ok(AgentId(id))
}

pub(super) async fn route(relay: &Relay, request: Request, next: Next) -> Response {
    let path = request.uri().path();
    let responses_v2 = path.starts_with("/api/v2/responses") || path.ends_with("/responses");
    if responses_v2 && request.extensions().get::<CallerContext>().is_none() {
        return v2::authentication_required();
    }
    let mut trace = OpenTrace::from_request(
        relay.observation_open_trace.get().is_some_and(|policy| {
            policy.as_deref().is_none_or(|policy| {
                crate::runtime_policy::enabled(
                    policy,
                    cma_runtime_policy::RuntimeSwitchKey::ObservationOpenTrace,
                )
            })
        }),
        &request,
        &relay.coordinator.instance_id,
        PROOF,
        layer1_public::rest::request_id_from_headers,
    );
    let Some(observation) = relay.observation.get() else {
        return trace::refuse(
            trace.as_ref(),
            Decision::ServiceMissing,
            None,
            None,
            http::unavailable,
        );
    };
    if !relay.coordinator.is_ready() {
        return trace::refuse(
            trace.as_ref(),
            Decision::CoordinatorNotReady,
            None,
            None,
            http::unavailable,
        );
    }
    let limit = if request.method() == Method::GET {
        0
    } else {
        crate::REQUEST_BODY_LIMIT_BYTES
    };
    let Ok(budget) = body_intake::reserve(&relay.body_budget, request.body(), limit) else {
        return trace::refuse(
            trace.as_ref(),
            Decision::BodyBudget,
            None,
            None,
            http::unavailable,
        );
    };
    let (parts, body) = request.into_parts();
    let Ok((bytes, _budget)) = body_intake::collect(body, budget).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let mut request = Request::from_parts(parts, Body::from(bytes.clone()));
    let snapshot_fallback = public_response_snapshot(&request);
    let control_fallback =
        request.headers().get(PROOF).is_none() && control::approval_reply(&request, &bytes);
    let permit = match relay.acquire(capacity::Class::Observer) {
        Ok(permit) => permit,
        Err(_) if control_fallback => {
            return control::durable(next.run(request)).await;
        }
        Err(_) => return capacity::refused(true),
    };
    let Some(context) = request.extensions().get::<CallerContext>() else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let credential = request
        .extensions()
        .get::<layer1_public::DelegatedCredential>()
        .map(layer1_public::DelegatedCredential::value);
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
                http::unavailable,
            );
        };
        let id = layer2_core::ids::AgentResponseId(
            tail.split('/').next().unwrap_or_default().to_owned(),
        );
        if let Err(error) = v2::validate_response_read_query(request.uri(), request.headers()) {
            return *error;
        }
        match commands
            .response_read_status(context, credential, &id, opening)
            .await
        {
            Ok(status) => status.receipt.agent_id,
            Err(error) => return v2::response_read_status_error(error),
        }
    } else {
        match agent(&request, &bytes) {
            Ok(id) => id,
            Err(_) if request.uri().path().starts_with("/api/v2/") => {
                return next.run(request).await;
            }
            Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    };
    // A peer proof only selects read custody. The handler authorizes commands.
    let authorized = match observation
        .reads
        .authorize_event_stream_with_opening_standing(context, credential, &id, opening)
        .await
    {
        Ok(value) => value,
        Err(error) if responses_v2 && request.method() == Method::GET => {
            return v2::response_read_authorization_error(error);
        }
        Err(_) => return public_access::refusal(StatusCode::NOT_FOUND.into()),
    };
    let Some(created) = authorized.incarnation().map(str::to_owned) else {
        return trace::refuse(
            trace.as_ref(),
            Decision::IncarnationMissing,
            None,
            None,
            http::unavailable,
        );
    };
    let peer = if let Some(raw) = request.headers().get(PROOF) {
        if request.headers().get_all(PROOF).iter().count() != 1 {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(verified) = raw.to_str().ok().and_then(|raw| {
            relay
                .authentication
                .verify(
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
    if peer.is_none() && control::finite_agui_replay(&request) {
        request.extensions_mut().insert(authorized);
        return http::retain(control::durable(next.run(request)).await, permit);
    }
    // The command ledger already serializes submissions and delivers them to
    // the execution owner. A personal caller can follow its durable response
    // here, without forwarding credentials through a second authentication.
    // Older peers still have to prove the exact read owner and epoch below.
    if peer.is_none()
        && responses_v2
        && request.method() == Method::POST
        && authorized.is_personal_owner()
    {
        let response = control::durable(next.run(request)).await;
        if let Some(trace) = trace {
            trace.opened(&response, None);
        }
        return http::retain(response, permit);
    }
    let resolve = async {
        if peer.is_some() {
            observation.store.peer_destination(&id, &created).await
        } else {
            observation.store.destination(&id, &created).await
        }
    };
    let destination = match tokio::time::timeout(Duration::from_secs(5), resolve).await {
        Ok(Ok(value)) => value,
        _ if snapshot_fallback => {
            return http::retain(control::durable(next.run(request)).await, permit);
        }
        Ok(Err(error)) => {
            use crate::store::agent_observation::ObservationDestinationError;
            let reason = match error {
                ObservationDestinationError::MemberUnavailable => {
                    Decision::ObservationMemberUnavailable
                }
                ObservationDestinationError::Dependency(_) => Decision::DestinationUnavailable,
            };
            return trace::refuse(trace.as_ref(), reason, None, None, http::unavailable);
        }
        Err(_) => {
            return trace::refuse(
                trace.as_ref(),
                Decision::DestinationDeadline,
                None,
                None,
                http::unavailable,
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
        if verified.owner != token || token.instance_id != relay.coordinator.instance_id {
            return trace::refuse(
                trace.as_ref(),
                Decision::PeerOwnerMismatch,
                Some(&token),
                Some(verified.owner.epoch),
                http::unavailable,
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
                    http::unavailable,
                );
            }
        }
        request.headers_mut().remove(PROOF);
    }
    if token.instance_id == relay.coordinator.instance_id {
        // Only a verified peer may request the internal admission envelope.
        let envelope = peer.is_some() && admission::requested(ingress::headers(&request));
        request.headers_mut().remove(admission::HEADER);
        if request.method() == Method::GET && request.uri().path().ends_with("/events") {
            request.extensions_mut().insert(authorized);
        }
        let response = async move {
            let _budget = _budget;
            let response = live::admitted_observation(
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
            admission::acknowledge(layer1_public::request_custody::drain(), response)
        } else {
            response.await
        };
        return http::retain(response, permit);
    }
    if peer.is_some() {
        return trace::refuse(
            trace.as_ref(),
            Decision::PeerReachedNonowner,
            Some(&token),
            None,
            http::unavailable,
        );
    }
    if snapshot_fallback || control_fallback {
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
        if snapshot_fallback {
            return http::retain(
                response_snapshot_fallback(response, next, fallback).await,
                permit,
            );
        }
        let response = http::retain(response, permit);
        return control::remote_fallback(response, next, fallback, http::unavailable).await;
    }
    http::retain(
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
fn wire_token(destination: &ObservationDestination) -> OwnershipToken {
    let token = &destination.authority.token;
    OwnershipToken {
        protocol: layer2_core::agent_ownership::PROTOCOL_VERSION,
        agent_id: token.agent_id.clone(),
        instance_id: token.instance_id.clone(),
        epoch: token.epoch,
    }
}

async fn forward(
    relay: &Relay,
    observation: &Observation,
    destination: ObservationDestination,
    request: Request,
    body: &[u8],
    trace: Option<&OpenTrace>,
) -> Response {
    let mut headers = HeaderMap::new();
    for (name, value) in ingress::headers(&request) {
        if authentication::forwarded(name.as_str()) {
            headers.append(name, value.clone());
        }
    }
    // Negotiation is covered by the same proof as the exact caller and URI.
    headers.insert(admission::HEADER, admission::VERSION.parse().unwrap());
    let token = wire_token(&destination);
    let headers = match relay.authentication.signed_headers(
        &relay.coordinator.instance_id,
        &token,
        request.method(),
        request.uri(),
        headers,
        body,
    ) {
        Ok(value) => value,
        Err(_) => {
            return trace::refuse(
                trace,
                Decision::SigningFailed,
                Some(&token),
                None,
                http::unavailable,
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
    let response = match tokio::time::timeout(
        LIVE_ADMISSION_DEADLINE,
        observation
            .client
            .request(request.method().clone(), url)
            .headers(headers)
            .body(body.to_vec())
            .send(),
    )
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            return trace::refuse(
                trace,
                Decision::PeerTransportFailed,
                Some(&token),
                None,
                http::unavailable,
            )
        }
        Err(_) => {
            return trace::refuse(
                trace,
                Decision::PeerAdmissionDeadline,
                Some(&token),
                None,
                http::unavailable,
            )
        }
    };
    // The peer has admitted capacity and custody. Cold replay now runs under
    // the existing read/transport bounds, outside the admission deadline.
    match admission::response_for_path(response, request.uri().path(), stream_contract).await {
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
            http::unavailable,
        ),
    }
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
