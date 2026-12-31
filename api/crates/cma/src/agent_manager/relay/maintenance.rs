//! Keep Sandbox claims on their worker while executing Agent effects at the owner.
use super::*;
use axum::{
    extract::State,
    response::{IntoResponse, Response},
    Extension, Json,
};
use cma_conversation_service::call_failure::{
    relay_failure_detail, relay_failure_response, CallFailure, CapacityKind,
};
use layer2_core::{
    agent_ownership::PROTOCOL_VERSION,
    sandbox::{
        store::{AgentStore, SandboxStore},
        RetainedRuntimeHydrator, Sandbox,
    },
};
use layer3_adapter::agent_sandbox::{
    RuntimeCapacityFailure, RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass,
};
use layer3_adapter::{
    hosted::HostedControlTransport,
    owner_control::{agent_target, OwnerControlRoute, OwnerControlRouter},
    wire::{RequestFrame, ResponseFrame},
    RuntimeHandle,
};
use std::collections::BTreeMap;

type Controls = Vec<(Arc<OwnerControlRoute>, Arc<dyn HostedControlTransport>)>;
const MAX_REPLY: usize = 16 * 1024 * 1024;

pub(super) struct Maintenance {
    store: Arc<crate::store::MongoSandboxStore>,
    hydrator: Arc<dyn RetainedRuntimeHydrator>,
    transports: BTreeMap<String, Arc<dyn HostedControlTransport>>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Call {
    transport: String,
    handle: RuntimeHandle,
    request: RequestFrame,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    owner: OwnershipToken,
    response: ResponseFrame,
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
        match self.destination(id).await {
            Ok(destination) => Ok(destination),
            Err(reason) => self.claim_destination(id, reason).await,
        }
    }

    async fn claim_destination(&self, id: &AgentId, previous: Refusal) -> Result<Destination, ()> {
        let started = tokio::time::Instant::now();
        let membership = bounded(self.coordinator.store.membership())
            .await
            .map_err(|_| ())?;
        membership.require_compatible().map_err(|_| ())?;
        if let Some(owner) = bounded(self.coordinator.store.owner(id))
            .await
            .map_err(|_| ())?
            .filter(|owner| owner.expires_at_ms > membership.now_ms)
        {
            if previous != Refusal::OwnerMissing || !self.coordinator.is_ready() {
                return Err(());
            }
            return self
                .destination_for_owner(id, owner, membership, started, None)
                .await
                .map_err(|_| ());
        }
        let target = bounded(self.coordinator.store.placement_target(id))
            .await
            .map_err(|_| ())?
            .ok_or(())?;
        let member = self
            .coordinator
            .store
            .parent_placement()
            .ok_or(())?
            .preferred_member(&target.sandbox_id, &membership)
            .map_err(|_| ())?
            .filter(|member| member.can_claim(membership.now_ms))
            .cloned()
            .ok_or(())?;
        if member.instance_id == self.coordinator.instance_id {
            self.coordinator
                .acquire_for_relay(id)
                .await
                .map_err(|_| ())?
                .ok_or(())?;
            return self.destination(id).await.map_err(|_| ());
        }
        // Epoch zero is a signed claim invitation, never execution authority.
        let token = OwnershipToken {
            agent_id: id.clone(),
            instance_id: member.instance_id.clone(),
            epoch: 0,
            protocol: PROTOCOL_VERSION,
        };
        let authority = Authority::new(
            token.clone(),
            tokio::time::Instant::now() + Duration::from_secs(5),
        );
        Ok(Destination {
            member,
            token,
            authority,
        })
    }

    async fn settings_destination(
        &self,
        id: &AgentId,
        deadline: tokio::time::Instant,
    ) -> Result<Destination, Refusal> {
        let (started, membership, owner) = self.read_owner(id, None).await?;
        let Some(draining) = membership
            .members
            .iter()
            .find(|member| member.instance_id == owner.token.instance_id)
            .filter(|member| member.draining && member.is_live(membership.now_ms))
        else {
            return self
                .destination_for_owner(id, owner, membership, started, None)
                .await;
        };

        self.after_owner_change(id, started, deadline, Some(draining))
            .await
    }

    // A heartbeat may wake a request during a handoff or pending acquisition.
    // Only this Agent's committed grant can address the single settings PATCH.
    async fn after_owner_change(
        &self,
        id: &AgentId,
        started: tokio::time::Instant,
        deadline: tokio::time::Instant,
        draining: Option<&Member>,
    ) -> Result<Destination, Refusal> {
        use layer2_core::agent_ownership::{MembershipUpdate, STORE_DEADLINE_MS};
        let mut updates = self.coordinator.subscribe_membership();
        let progress = updates.wait_for(|update| match update {
            MembershipUpdate::Unavailable { .. } => true,
            MembershipUpdate::Confirmed(view) => {
                view.sample_started_at >= started
                    && draining.is_none_or(|draining| {
                        view.membership
                            .members
                            .iter()
                            .find(|member| member.instance_id == draining.instance_id)
                            .is_none_or(|member| member.owned_agents < draining.owned_agents)
                    })
            }
        });
        let until = deadline.min(started + Duration::from_millis(STORE_DEADLINE_MS));
        let confirmed = matches!(
            &*tokio::time::timeout_at(until, progress)
                .await
                .map_err(|_| match draining {
                    Some(_) => Refusal::OwnerMemberUnavailable,
                    None => Refusal::OwnerMissing,
                })?
                .map_err(|_| Refusal::MembershipUnavailable)?,
            MembershipUpdate::Confirmed(_)
        );
        if !confirmed {
            return Err(Refusal::MembershipUnavailable);
        }
        tokio::time::timeout_at(deadline, self.destination(id))
            .await
            .map_err(|_| Refusal::OwnerLookupUnavailable)?
    }

    pub(super) async fn ingress_destination(
        &self,
        id: &AgentId,
        settings_deadline: Option<tokio::time::Instant>,
    ) -> Result<Destination, Refusal> {
        let Some(deadline) = settings_deadline else {
            return self.destination(id).await;
        };
        match self.settings_destination(id, deadline).await {
            Err(Refusal::OwnerMissing) => {}
            result => return result,
        }
        if !bounded(self.coordinator.store.has_owner_history(id))
            .await
            .map_err(|_| Refusal::OwnerLookupUnavailable)?
        {
            return Err(Refusal::OwnerMissing);
        }

        let destination = self
            .claim_destination(id, Refusal::OwnerMissing)
            .await
            .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::ControlDestination))?;
        if destination.token.epoch != 0 {
            return Ok(destination);
        }

        // Invite the preferred member to acquire. Only a subsequent durable owner
        // observation can address the signed public mutation.
        let request = axum::http::Request::head(format!("{PREFIX}/control/{id}"))
            .body(axum::body::Body::empty())
            .map_err(|_| Refusal::InvalidAgent)?;
        let until = destination
            .authority
            .established_deadline()
            .ok_or(Refusal::OwnerMissing)?;
        let response = forward::send(
            &PeerTransport(self),
            destination,
            &request,
            &[],
            None,
            deadline.min(until),
            None,
        )
        .await
        .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::ControlDestination))?;
        // A competing claimant can publish while this read-only invitation is
        // refused. Only the committed destination can receive the first PATCH.
        if !matches!(
            response.status(),
            axum::http::StatusCode::NO_CONTENT | axum::http::StatusCode::SERVICE_UNAVAILABLE
        ) {
            return Err(Refusal::OwnerMissing);
        }
        let started = tokio::time::Instant::now();
        match self.destination(id).await {
            Err(Refusal::OwnerMissing) => {
                self.after_owner_change(id, started, deadline, None).await
            }
            result => result,
        }
    }

    async fn check_lineage(
        &self,
        id: &AgentId,
        handle: &RuntimeHandle,
    ) -> Result<Option<Sandbox>, ()> {
        let maintenance = self.maintenance.get().ok_or(())?;
        let agent = tokio::time::timeout(Duration::from_secs(2), maintenance.store.get_agent(id))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        let Some(agent) = agent else {
            if bounded(self.coordinator.store.has_owner_history(id))
                .await
                .map_err(|_| ())?
            {
                return Err(());
            }
            return Ok(None);
        };
        let sandbox = tokio::time::timeout(
            Duration::from_secs(2),
            maintenance.store.get_sandbox(&agent.sandbox_id),
        )
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?
        .ok_or(())?;
        if sandbox
            .runtime
            .as_ref()
            .is_none_or(|runtime| runtime.runtime_id != handle.as_str())
        {
            return Err(());
        }
        Ok(Some(sandbox))
    }

    async fn control_call(
        &self,
        transport: &str,
        handle: &RuntimeHandle,
        request: &RequestFrame,
        id: &AgentId,
    ) -> Result<ResponseFrame, CallFailure<layer3_adapter::AdapterError>> {
        let _permit = self
            .acquire(capacity::Class::Control)
            .map_err(|_| CallFailure::RelayCapacity)?;
        let destination = self.control_destination(id).await?;
        let reply = if destination.member.instance_id == self.coordinator.instance_id {
            let transport = self
                .maintenance
                .get()
                .and_then(|maintenance| maintenance.transports.get(transport))
                .ok_or(())?;
            let response = destination
                .authority
                .run(transport.exchange(handle, request.clone()))
                .await
                .map_err(|_| ())?
                .map_err(CallFailure::Runtime)?;
            Reply {
                owner: destination.token.clone(),
                response,
            }
        } else {
            let call = Call {
                transport: transport.into(),
                handle: handle.clone(),
                request: request.clone(),
            };
            let body = serde_json::to_vec(&call).map_err(|_| ())?;
            if body.len() > crate::REQUEST_BODY_LIMIT_BYTES {
                return Err(CallFailure::Unavailable);
            }
            let uri: axum::http::Uri = format!("{PREFIX}/control/{id}").parse().map_err(|_| ())?;
            let mut headers = axum::http::HeaderMap::new();
            headers.insert(
                axum::http::header::CONTENT_TYPE,
                axum::http::HeaderValue::from_static("application/json"),
            );
            let headers = self.authentication.signed_headers(
                &self.coordinator.instance_id,
                &destination.token,
                &axum::http::Method::POST,
                &uri,
                headers,
                &body,
            )?;
            let url = format!(
                "{}{}",
                destination.member.relay_address.trim_end_matches('/'),
                uri
            );
            tokio::time::timeout(Duration::from_secs(60), async {
                let mut response = self
                    .client
                    .post(url)
                    .headers(headers)
                    .body(body)
                    .send()
                    .await
                    .map_err(|_| ())?;
                if !response.status().is_success() {
                    return Err(CallFailure::remote(response, |kind| {
                        runtime_capacity_error(kind, RuntimeWorkloadClass::Control)
                    })
                    .await);
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
                    if chunk.len() > MAX_REPLY.saturating_sub(bytes.len()) {
                        return Err(CallFailure::Unavailable);
                    }
                    bytes.extend_from_slice(&chunk);
                }
                serde_json::from_slice::<Reply>(&bytes).map_err(|_| CallFailure::Unavailable)
            })
            .await
            .map_err(|_| ())??
        };
        if reply.owner.agent_id != *id
            || reply.owner.instance_id != destination.member.instance_id
            || (destination.token.epoch != 0 && reply.owner != destination.token)
        {
            return Err(CallFailure::Unavailable);
        }
        bounded(self.coordinator.store.check(&reply.owner))
            .await
            .map_err(|_| ())?;
        layer2_core::agent_ownership::observe_transport(reply.owner).map_err(|_| ())?;
        Ok(reply.response)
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
        match self.check_lineage(&id, handle).await {
            Ok(None) => None,
            Ok(Some(_)) => Some(
                self.control_call(transport, handle, request, &id)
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
    let Some(authority) = layer2_core::agent_ownership::execution_authority() else {
        return control_unavailable(Refusal::ExecutionAuthorityMissing);
    };
    if agent_target(&call.request) != Some(authority.token.agent_id.as_str()) {
        return control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ExecutionAgent));
    }
    let Ok(Some(sandbox)) = relay
        .check_lineage(&authority.token.agent_id, &call.handle)
        .await
    else {
        return control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ControlLineage));
    };
    let Some(binding) = sandbox.runtime.as_ref() else {
        return control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ControlLineage));
    };
    let Some((hydrator, transport)) = relay.maintenance.get().and_then(|maintenance| {
        maintenance
            .transports
            .get(&call.transport)
            .map(|transport| (&maintenance.hydrator, transport))
    }) else {
        return control_unavailable(Refusal::ControlTransportMissing);
    };
    match tokio::time::timeout(Duration::from_secs(60), async {
        // The sender's process-local native binding does not travel with the signed frame.
        hydrator
            .hydrate(&sandbox, binding)
            .await
            .map_err(|err| (err, Refusal::ControlBindingUnavailable))?;
        transport
            .exchange(&call.handle, call.request)
            .await
            .map_err(|err| (err, Refusal::ControlExchangeFailed))
    })
    .await
    {
        Ok(Ok(response)) => Json(Reply {
            owner: authority.token.clone(),
            response,
        })
        .into_response(),
        Ok(Err((error, reason))) => call_failure_response(error, reason),
        _ => control_unavailable(Refusal::ControlExchangeDeadline),
    }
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
