//! Keep Sandbox claims on their worker while executing Agent effects at the owner.

use crate::{
    call_failure::{CallFailure, CapacityKind},
    forward,
    ownership::borrow_owner_stamp,
    relay_capacity::Permit,
    relay_diagnostics::{AuthorityCheck, Refusal},
    relay_live_policy::{
        live_observation_scope, live_owner_is_local, live_peer_reply, LivePeerReply,
    },
    relay_maintenance_policy::{
        maintenance_claim_invitation, maintenance_draining_owner, maintenance_exchange, maintenance_member_index,
        maintenance_invitation_reply, maintenance_lease_live, maintenance_missing_agent,
        maintenance_reply_capacity, maintenance_reply_owner, maintenance_request_capacity,
        maintenance_resume_current_owner, maintenance_runtime_matches, maintenance_sample_progress,
        maintenance_settings_resolution, maintenance_wait_refusal, MaintenanceExchange,
        SettingsOwnerResolution,
    },
};
use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, Uri},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    agent_ownership::{
        bounded, execution_authority, Authority, Member, Membership, OwnershipCoordinator,
        OwnershipLease, OwnershipToken, PROTOCOL_VERSION,
    },
    sandbox::{
        store::{AgentStore, SandboxStore},
        RuntimeBinding, Sandbox,
    },
    AgentId,
};
use serde::{de::DeserializeOwned, Serialize};
use std::{future::Future, sync::Arc, time::Duration};
use tokio::time::Instant;

const MAX_REPLY: usize = 16 * 1024 * 1024;

#[derive(Clone)]
pub struct Destination {
    pub member: Member,
    pub token: OwnershipToken,
    pub authority: Arc<Authority>,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call<Handle, Frame> {
    transport: String,
    handle: Handle,
    request: Frame,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply<Frame> {
    owner: OwnershipToken,
    response: Frame,
}

pub trait MaintenanceHost: Sync {
    type Error: Send;
    type Handle: Clone + Send + Sync + Serialize + DeserializeOwned;
    type RequestFrame: Clone + Send + Sync + Serialize + DeserializeOwned;
    type ResponseFrame: Send + Serialize + DeserializeOwned;
    type Hydrator: ?Sized + Sync;
    type Transport: ?Sized + Sync;

    fn coordinator(&self) -> &Arc<OwnershipCoordinator>;
    fn stores(&self) -> Option<(&dyn AgentStore, &dyn SandboxStore)>;
    fn services(&self, transport: &str) -> Option<(&Self::Hydrator, &Self::Transport)>;
    fn client(&self) -> &reqwest::Client;
    fn prefix(&self) -> &'static str;
    fn request_limit(&self) -> usize;
    fn acquire_control(&self) -> Result<Permit, ()>;

    fn destination(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Destination, Refusal>> + Send;

    fn read_owner(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<(Instant, Membership, OwnershipLease), Refusal>> + Send;

    fn destination_for_owner(
        &self,
        id: &AgentId,
        owner: OwnershipLease,
        membership: Membership,
        started: Instant,
    ) -> impl Future<Output = Result<Destination, Refusal>> + Send;

    fn invite(
        &self,
        destination: Destination,
        request: Request,
        deadline: Instant,
    ) -> impl Future<Output = Result<reqwest::Response, forward::Failure>> + Send;

    fn sign_control(
        &self,
        token: &OwnershipToken,
        uri: &Uri,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, ()>;

    fn hydrate(
        &self,
        hydrator: &Self::Hydrator,
        sandbox: &Sandbox,
        binding: &RuntimeBinding,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn exchange(
        &self,
        transport: &Self::Transport,
        handle: &Self::Handle,
        request: Self::RequestFrame,
    ) -> impl Future<Output = Result<Self::ResponseFrame, Self::Error>> + Send;

    fn handle_str(handle: &Self::Handle) -> &str;
    fn agent_target(request: &Self::RequestFrame) -> Option<&str>;
    fn runtime_capacity(kind: CapacityKind) -> Self::Error;
    fn control_unavailable(reason: Refusal) -> Response;
    fn call_failure_response(error: Self::Error, reason: Refusal) -> Response;
}

// formal: core — Use the retained owner or run the established claim path. | relay_maintenance_policy::maintenance_resume_current_owner
pub async fn control_destination<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
) -> Result<Destination, ()> {
    match host.destination(id).await {
        Ok(destination) => Ok(destination),
        Err(reason) => claim_destination(host, id, reason).await,
    }
}

// formal: core — Keep the Store-sampled lease and the original owner admission before choosing the destination. | relay_maintenance_policy::maintenance_lease_live
async fn claim_destination<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
    previous: Refusal,
) -> Result<Destination, ()> {
    let started = tokio::time::Instant::now();
    let membership = bounded(host.coordinator().store.membership())
        .await
        .map_err(|_| ())?;
    membership.require_compatible().map_err(|_| ())?;
    if let Some(owner) = bounded(host.coordinator().store.owner(id))
        .await
        .map_err(|_| ())?
        .filter(|owner| maintenance_lease_live(owner.expires_at_ms, membership.now_ms))
    {
        if !maintenance_resume_current_owner(previous, || host.coordinator().is_ready()) {
            return Err(());
        }
        return host
            .destination_for_owner(id, owner, membership, started)
            .await
            .map_err(|_| ());
    }
    let target = bounded(host.coordinator().store.placement_target(id))
        .await
        .map_err(|_| ())?
        .ok_or(())?;
    let member = host
        .coordinator()
        .store
        .parent_placement()
        .ok_or(())?
        .preferred_member(&target.sandbox_id, &membership)
        .map_err(|_| ())?
        .filter(|member| member.can_claim(membership.now_ms))
        .cloned()
        .ok_or(())?;
    if live_owner_is_local(&member.instance_id, &host.coordinator().instance_id) {
        host.coordinator()
            .acquire_for_relay(id)
            .await
            .map_err(|_| ())?
            .ok_or(())?;
        return host.destination(id).await.map_err(|_| ());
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

// formal: core — Keep the first identity match and wait only while that member remains live and draining. | relay_maintenance_policy::maintenance_draining_owner
async fn settings_destination<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
    deadline: tokio::time::Instant,
) -> Result<Destination, Refusal> {
    let (started, membership, owner) = host.read_owner(id).await?;
    let observed = member_rows(&membership.members);
    let Some(draining) = maintenance_draining_owner(&owner.token.instance_id, membership.now_ms, &observed)
        .and_then(|index| membership.members.get(index))
    else {
        return host
            .destination_for_owner(id, owner, membership, started)
            .await;
    };

    after_owner_change(host, id, started, deadline, Some(draining)).await
}

// formal: no decision — Borrow each original membership row in the same order for owner selection.
fn member_rows(members: &[Member]) -> Vec<(&str, i64, bool)> {
    members.iter().map(|member| (member.instance_id.as_str(), member.expires_at_ms, member.draining)).collect()
}

// A heartbeat may wake a request during a handoff or pending acquisition.
// Only this Agent's committed grant can address the single settings PATCH.
// formal: core — Observe only a current membership sample and keep the same draining progress and timeout result. | relay_maintenance_policy::maintenance_sample_progress
async fn after_owner_change<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
    started: tokio::time::Instant,
    deadline: tokio::time::Instant,
    draining: Option<&Member>,
) -> Result<Destination, Refusal> {
    use layer2_core::agent_ownership::{MembershipUpdate, STORE_DEADLINE_MS};
    let mut updates = host.coordinator().subscribe_membership();
    let progress = updates.wait_for(|update| match update {
        MembershipUpdate::Unavailable { .. } => true,
        MembershipUpdate::Confirmed(view) => maintenance_sample_progress(
            view.sample_started_at >= started,
            draining.map(|member| member.owned_agents),
            || {
                draining.and_then(|draining| {
                    let members = &view.membership.members;
                    let observed = member_rows(members);
                    maintenance_member_index(&draining.instance_id, &observed)
                        .and_then(|index| members.get(index))
                        .map(|member| member.owned_agents)
                })
            },
        ),
    });
    let until = deadline.min(started + Duration::from_millis(STORE_DEADLINE_MS));
    let confirmed = matches!(
        &*tokio::time::timeout_at(until, progress)
            .await
            .map_err(|_| maintenance_wait_refusal(draining.is_some()))?
            .map_err(|_| Refusal::MembershipUnavailable)?,
        MembershipUpdate::Confirmed(_)
    );
    if !confirmed {
        return Err(Refusal::MembershipUnavailable);
    }
    tokio::time::timeout_at(deadline, host.destination(id))
        .await
        .map_err(|_| Refusal::OwnerLookupUnavailable)?
}

// formal: core — Use an invitation only for epoch zero and reread the committed owner before proceeding. | relay_maintenance_policy::maintenance_claim_invitation
pub async fn ingress_destination<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
    settings_deadline: Option<tokio::time::Instant>,
) -> Result<Destination, Refusal> {
    let Some(deadline) = settings_deadline else {
        return host.destination(id).await;
    };
    match maintenance_settings_resolution(settings_destination(host, id, deadline).await) {
        SettingsOwnerResolution::Missing => {}
        SettingsOwnerResolution::Destination(destination) => return Ok(destination),
        SettingsOwnerResolution::Refuse(refusal) => return Err(refusal),
    }
    if !bounded(host.coordinator().store.has_owner_history(id))
        .await
        .map_err(|_| Refusal::OwnerLookupUnavailable)?
    {
        return Err(Refusal::OwnerMissing);
    }

    let destination = claim_destination(host, id, Refusal::OwnerMissing)
        .await
        .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::ControlDestination))?;
    if !maintenance_claim_invitation(destination.token.epoch) {
        return Ok(destination);
    }

    // Invite the preferred member to acquire. Only a subsequent durable owner
    // observation can address the signed public mutation.
    let request = axum::http::Request::head(format!("{}/control/{id}", host.prefix()))
        .body(Body::empty())
        .map_err(|_| Refusal::InvalidAgent)?;
    let until = destination
        .authority
        .established_deadline()
        .ok_or(Refusal::OwnerMissing)?;
    let response = host
        .invite(destination, request, deadline.min(until))
        .await
        .map_err(|_| Refusal::AuthorityChanged(AuthorityCheck::ControlDestination))?;
    // A competing claimant can publish while this read-only invitation is
    // refused. Only the committed destination can receive the first PATCH.
    if !maintenance_invitation_reply(response.status().as_u16()) {
        return Err(Refusal::OwnerMissing);
    }
    let started = tokio::time::Instant::now();
    match maintenance_settings_resolution(host.destination(id).await) {
        SettingsOwnerResolution::Missing => {
            after_owner_change(host, id, started, deadline, None).await
        }
        SettingsOwnerResolution::Destination(destination) => Ok(destination),
        SettingsOwnerResolution::Refuse(refusal) => Err(refusal),
    }
}

// formal: core — Keep the original Store reads and require the exact retained runtime. | relay_maintenance_policy::maintenance_runtime_matches
pub async fn check_lineage<H: MaintenanceHost>(
    host: &H,
    id: &AgentId,
    handle: &H::Handle,
) -> Result<Option<Sandbox>, ()> {
    let (agents, sandboxes) = host.stores().ok_or(())?;
    let agent = tokio::time::timeout(Duration::from_secs(2), agents.get_agent(id))
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
    let Some(agent) = agent else {
        let owned_before = bounded(host.coordinator().store.has_owner_history(id))
            .await
            .map_err(|_| ())?;
        if maintenance_missing_agent(owned_before) {
            return Ok(None);
        }
        return Err(());
    };
    let sandbox = tokio::time::timeout(
        Duration::from_secs(2),
        sandboxes.get_sandbox(&agent.sandbox_id),
    )
    .await
    .map_err(|_| ())?
    .map_err(|_| ())?
    .ok_or(())?;
    let retained = sandbox
        .runtime
        .as_ref()
        .map(|runtime| runtime.runtime_id.as_str());
    if !maintenance_runtime_matches(retained, H::handle_str(handle)) {
        return Err(());
    }
    Ok(Some(sandbox))
}

// formal: core — Bind the reply to the requested Agent and selected owner before the durable owner check. | relay_maintenance_policy::maintenance_reply_owner
pub async fn control_call<H: MaintenanceHost>(
    host: &H,
    transport: &str,
    handle: &H::Handle,
    request: &H::RequestFrame,
    id: &AgentId,
) -> Result<H::ResponseFrame, CallFailure<H::Error>> {
    let _permit = host
        .acquire_control()
        .map_err(|_| CallFailure::RelayCapacity)?;
    let destination = control_destination(host, id).await?;
    let reply = if live_owner_is_local(
        &destination.member.instance_id,
        &host.coordinator().instance_id,
    ) {
        let (_, transport) = host.services(transport).ok_or(())?;
        let response = destination
            .authority
            .run(host.exchange(transport, handle, request.clone()))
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
        if !maintenance_request_capacity(host.request_limit(), body.len()) {
            return Err(CallFailure::Unavailable);
        }
        let uri: Uri = format!("{}/control/{id}", host.prefix())
            .parse()
            .map_err(|_| ())?;
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::CONTENT_TYPE,
            axum::http::HeaderValue::from_static("application/json"),
        );
        let headers = host.sign_control(&destination.token, &uri, headers, &body)?;
        let url = format!(
            "{}{}",
            destination.member.relay_address.trim_end_matches('/'),
            uri
        );
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut response = host
                .client()
                .post(url)
                .headers(headers)
                .body(body)
                .send()
                .await
                .map_err(|_| ())?;
            if !matches!(
                live_peer_reply(response.status().as_u16()),
                LivePeerReply::Accepted
            ) {
                return Err(CallFailure::remote(response, H::runtime_capacity).await);
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| ())? {
                if !maintenance_reply_capacity(MAX_REPLY, bytes.len(), chunk.len()) {
                    return Err(CallFailure::Unavailable);
                }
                bytes.extend_from_slice(&chunk);
            }
            serde_json::from_slice::<Reply<H::ResponseFrame>>(&bytes)
                .map_err(|_| CallFailure::Unavailable)
        })
        .await
        .map_err(|_| ())??
    };
    let sent = borrow_owner_stamp(
        &destination.token.agent_id.0,
        &destination.token.instance_id,
        destination.token.epoch,
        destination.token.protocol,
    );
    let received = borrow_owner_stamp(
        &reply.owner.agent_id.0,
        &reply.owner.instance_id,
        reply.owner.epoch,
        reply.owner.protocol,
    );
    if !maintenance_reply_owner(id.as_str(), &destination.member.instance_id, sent, received) {
        return Err(CallFailure::Unavailable);
    }
    bounded(host.coordinator().store.check(&reply.owner))
        .await
        .map_err(|_| ())?;
    layer2_core::agent_ownership::observe_transport(reply.owner).map_err(|_| ())?;
    Ok(reply.response)
}

// formal: core — Require the exact execution Agent and retained lineage before hydrating or exchanging a control. | relay_live_policy::live_observation_scope
pub async fn serve<H: MaintenanceHost>(
    host: &H,
    call: Call<H::Handle, H::RequestFrame>,
) -> Response {
    let Some(authority) = execution_authority() else {
        return H::control_unavailable(Refusal::ExecutionAuthorityMissing);
    };
    if !live_observation_scope(
        authority.token.agent_id.as_str(),
        H::agent_target(&call.request),
    ) {
        return H::control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ExecutionAgent));
    }
    let Ok(Some(sandbox)) = check_lineage(host, &authority.token.agent_id, &call.handle).await
    else {
        return H::control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ControlLineage));
    };
    let Some(binding) = sandbox.runtime.as_ref() else {
        return H::control_unavailable(Refusal::AuthorityChanged(AuthorityCheck::ControlLineage));
    };
    let Some((hydrator, transport)) = host.services(&call.transport) else {
        return H::control_unavailable(Refusal::ControlTransportMissing);
    };
    let observed = tokio::time::timeout(Duration::from_secs(60), async {
        // The sender's process-local native binding does not travel with the signed frame.
        host.hydrate(hydrator, &sandbox, binding)
            .await
            .map_err(|err| (err, Refusal::ControlBindingUnavailable))?;
        host.exchange(transport, &call.handle, call.request)
            .await
            .map_err(|err| (err, Refusal::ControlExchangeFailed))
    })
    .await;
    match maintenance_exchange(observed) {
        MaintenanceExchange::Reply(response) => Json(Reply {
            owner: authority.token.clone(),
            response,
        })
        .into_response(),
        MaintenanceExchange::Refusal(error, reason) => H::call_failure_response(error, reason),
        MaintenanceExchange::Deadline => H::control_unavailable(Refusal::ControlExchangeDeadline),
    }
}
