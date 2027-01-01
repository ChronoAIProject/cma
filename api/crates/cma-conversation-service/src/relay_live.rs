//! Live Agent subscription and peer frame transport.

use crate::ownership::exact_ownership_token;
use crate::relay_capacity::Permit;
use crate::relay_diagnostics::{record_peer_live_response, AuthorityCheck, Refusal};
use crate::relay_live_policy::{
    live_admission_reply, live_control_query, live_follow_interrupt, live_fragment_allowed,
    live_frame_delimiter, live_frame_room, live_lag_shape, live_local_delivery,
    live_observation_scope, live_owner_is_local, live_peer_chunk, live_peer_open, live_peer_reply,
    live_read_scope, live_renewal_deadline, live_retirement_exit, live_retirement_notice,
    live_retirement_shape, LiveExit, LiveLaneAction, LiveLaneObservation, LivePeerChunk,
    LivePeerOpen, LivePeerReply, LiveReadScope,
};
use axum::{
    body::Body,
    http::{HeaderMap, Uri},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use layer2_core::{
    agent_ownership::{
        bounded, execution_authority, Authority, Member, OwnershipCoordinator, OwnershipToken,
    },
    sandbox::{
        AgentLiveDelivery, AgentLiveError, AgentLiveFragment, AgentLivePublisher, AgentLiveSource,
        AgentLiveSubscription, DurableAgentUpdateRecorder,
    },
    AgentId,
};
use std::{
    future::Future,
    sync::{Arc, Weak},
    time::Duration,
};
use tokio::{sync::broadcast::error::RecvError, time::Instant};

/// An unanswered owner falls back to durable replay.
pub const LIVE_ADMISSION_DEADLINE: Duration = Duration::from_secs(3);
const MAX_FRAME: usize = 128 * 1024;

pub struct LiveDestination {
    pub member: Member,
    pub token: OwnershipToken,
    pub authority: Arc<Authority>,
}

/// The installed relay supplies observations and effects from the existing host.
pub trait LiveRelayHost: Send + Sync + 'static {
    fn coordinator(&self) -> &Arc<OwnershipCoordinator>;
    fn updates(&self) -> &Weak<DurableAgentUpdateRecorder>;
    fn client(&self) -> &reqwest::Client;
    fn acquire_observer(&self) -> Result<Permit, ()>;
    fn spawn_live(&self, task: impl Future<Output = ()> + Send + 'static) -> bool;
    fn destination(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<LiveDestination, Refusal>> + Send;
    fn signed_live_request(&self, token: &OwnershipToken) -> Option<(Uri, HeaderMap)>;
    fn peer_live_request_id(&self, headers: &HeaderMap) -> Option<uuid::Uuid>;
    fn unavailable(&self) -> Response;
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    owner: OwnershipToken,
    fragment: Option<AgentLiveFragment>,
    #[serde(default)]
    head_changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    control: Option<Control>,
}

#[derive(serde::Serialize, serde::Deserialize)]
enum Control {
    Retired,
    Lagged(u64),
}

tokio::task_local! {
    static READ_ADMISSION: AgentId;
}

// formal: no decision — Scope the original Agent and return the supplied future output.
pub async fn admitted_observation<F: Future>(id: AgentId, future: F) -> F::Output {
    READ_ADMISSION.scope(id, future).await
}

struct LiveSource<Host>(Arc<Host>);

impl<Host: LiveRelayHost> AgentLiveSource for LiveSource<Host> {
    // formal: core — Apply the same admission and project its optional subscription. | relay_live_policy::live_read_scope
    fn subscribe(&self, id: &AgentId) -> Option<AgentLiveSubscription> {
        self.try_subscribe(id).ok().flatten()
    }
    // formal: core — Keep the admitted Agent and observation read before using or acquiring the observer slot. | relay_live_policy::live_read_scope
    fn try_subscribe(&self, id: &AgentId) -> Result<Option<AgentLiveSubscription>, AgentLiveError> {
        // Read custody already admitted this response through the relay. Its
        // body retains that one observer permit; the local hint lane adds none.
        let admitted = READ_ADMISSION.try_with(Clone::clone).ok();
        match live_read_scope(id.as_str(), admitted.as_ref().map(AgentId::as_str)) {
            LiveReadScope::Refuse => return Err(AgentLiveError::Unavailable),
            LiveReadScope::CheckObservation => {
                let observed = layer2_core::sandbox::agent_observation::observation_agent();
                if !live_observation_scope(id.as_str(), observed.as_ref().map(AgentId::as_str)) {
                    return Err(AgentLiveError::Unavailable);
                }
                return Ok(self
                    .0
                    .updates()
                    .upgrade()
                    .map(|updates| updates.subscribe_local(id).with_lag_limit(200)));
            }
            LiveReadScope::AcquireObserver => {}
        }
        let permit = self
            .0
            .acquire_observer()
            .map_err(|_| AgentLiveError::Capacity)?;
        let (publisher, subscription) = AgentLiveSubscription::channel();
        let (ready, admission) = tokio::sync::oneshot::channel();
        let relay = self.0.clone();
        let id = id.clone();
        let follow = async move {
            let _permit = permit;
            tokio::select! {
                _ = publisher.closed() => (),
                _ = follow(relay.as_ref(), id, &publisher, Some(ready)) => (),
            }
        };
        if !self.0.spawn_live(follow) {
            return Err(AgentLiveError::Capacity);
        }
        Ok(Some(subscription.with_admission_deadline(
            admission,
            LIVE_ADMISSION_DEADLINE,
        )))
    }
}

pub type LiveAdmission = Option<tokio::sync::oneshot::Sender<Result<(), AgentLiveError>>>;
// formal: core — Consume the original optional one-shot and forward the exact selected reply. | relay_live_policy::live_admission_reply
fn admitted(admission: &mut LiveAdmission, result: Result<(), AgentLiveError>) {
    if let Some((sender, reply)) = live_admission_reply(admission.take(), result) {
        let _ = sender.send(reply);
    }
}

// formal: no decision — Install the existing live source around the supplied relay host.
pub fn live_source(host: Arc<impl LiveRelayHost>) -> Arc<dyn AgentLiveSource> {
    Arc::new(LiveSource(host))
}

// formal: core — Apply the exact resolved instance and exit action in the original follower loop. | relay_live_policy::live_owner_is_local
async fn follow(
    host: &impl LiveRelayHost,
    id: AgentId,
    publisher: &AgentLivePublisher,
    mut admission: LiveAdmission,
) {
    while host.coordinator().is_ready() {
        if let Ok(destination) = host.destination(&id).await {
            let authority = destination.authority.clone();
            let exit = if live_owner_is_local(
                &destination.member.instance_id,
                &host.coordinator().instance_id,
            ) {
                follow_local(host, &authority, publisher, &mut admission).await
            } else {
                let exit = follow_remote(host, destination, publisher, &mut admission).await;
                authority.revoke();
                exit
            };
            tracing::debug!(
                target: "cma::agent_manager::relay::live",
                agent = %id,
                owner_epoch = authority.token.epoch,
                local = live_owner_is_local(&authority.token.instance_id, &host.coordinator().instance_id),
                reason = ?exit,
                "Agent live relay exited"
            );
            if live_follow_interrupt(exit) {
                publisher.interrupted(
                    authority.token.clone(),
                    Instant::now() + LIVE_ADMISSION_DEADLINE,
                );
            } else {
                publisher.gap();
            }
        }
        admitted(&mut admission, Ok(()));
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

// formal: core — Apply the real fragment custody and preserve lane exit, gap and lag outcomes. | relay_live_policy::live_local_delivery
async fn follow_local(
    host: &impl LiveRelayHost,
    authority: &Arc<Authority>,
    publisher: &AgentLivePublisher,
    admission: &mut LiveAdmission,
) -> LiveExit {
    let Some(updates) = host.updates().upgrade() else {
        return LiveExit::OwnerUnavailable;
    };
    let mut lane = updates.subscribe_local(&authority.token.agent_id);
    publisher.attached(authority.clone(), host.coordinator().clone());
    admitted(admission, Ok(()));
    loop {
        tokio::select! {
            biased;
            _ = authority.revoked() => return retirement(&lane),
            fragment = lane.recv() => {
                match lane_action(fragment, &authority.token, true) {
                    LiveLaneAction::Publish(fragment) => publisher.publish(fragment, authority.clone()),
                    LiveLaneAction::Gap => publisher.gap(),
                    LiveLaneAction::Lagged(count) => publisher.lagged(count),
                    LiveLaneAction::Stop => return LiveExit::OwnerUnavailable,
                }
            }
        }
    }
}

// formal: core — Apply the checked lane action to the native receive result and exact owner check. | relay_live_policy::live_local_delivery
fn lane_action(
    observed: Result<AgentLiveDelivery, RecvError>,
    token: &OwnershipToken,
    controls: bool,
) -> LiveLaneAction<AgentLiveDelivery> {
    let event = match observed {
        Ok(fragment) if fragment.is_current_for(token) => LiveLaneObservation::Current(fragment),
        Ok(_) => LiveLaneObservation::Stale,
        Err(RecvError::Lagged(count)) => LiveLaneObservation::Lagged(count),
        Err(RecvError::Closed) => LiveLaneObservation::Closed,
    };
    live_local_delivery(event, controls)
}

// formal: core — Retain the peer reply, exact lease and bounded frame decisions in receive order. | relay_live_policy::live_peer_reply
pub async fn follow_remote(
    host: &impl LiveRelayHost,
    destination: LiveDestination,
    publisher: &AgentLivePublisher,
    admission: &mut LiveAdmission,
) -> LiveExit {
    let Some((uri, headers)) = host.signed_live_request(&destination.token) else {
        return LiveExit::PeerAdmission;
    };
    let peer_request_id = host.peer_live_request_id(&headers);
    let url = format!(
        "{}{}",
        destination.member.relay_address.trim_end_matches('/'),
        uri
    );
    let observed = tokio::time::timeout(
        LIVE_ADMISSION_DEADLINE,
        host.client().get(url).headers(headers).send(),
    )
    .await;
    let response = match live_peer_open(observed) {
        LivePeerOpen::Response(response) => response,
        LivePeerOpen::Transport => return LiveExit::PeerTransport,
        LivePeerOpen::Timeout => return LiveExit::PeerTimeout,
    };
    let status = response.status();
    let reply = live_peer_reply(status.as_u16());
    if reply != LivePeerReply::Accepted {
        if let Some(request_id) = peer_request_id {
            record_peer_live_response(request_id, "follower", status, Refusal::PeerResponse);
        }
        let error = if reply == LivePeerReply::Capacity {
            metrics::counter!("cma_relay_refusals_total", "class" => "observer", "reason" => "remote_capacity").increment(1);
            AgentLiveError::Capacity
        } else {
            AgentLiveError::Unavailable
        };
        admitted(admission, Err(error));
        return LiveExit::PeerAdmission;
    }
    // A successful response opens an owner subscription. The reader
    // rechecks the exact lease before treating this as a successor.
    publisher.attached(destination.authority.clone(), host.coordinator().clone());
    admitted(admission, Ok(()));
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = destination.authority.revoked() => return LiveExit::AuthorityUnavailable,
            observed = tokio::time::timeout(Duration::from_secs(5), stream.next()) => {
                match live_peer_chunk(observed, !buffer.is_empty()) {
                    LivePeerChunk::Data(chunk) => chunk,
                    LivePeerChunk::End => return LiveExit::PeerEof,
                    LivePeerChunk::PartialFrame => return LiveExit::PeerPartialFrame,
                    LivePeerChunk::Transport => return LiveExit::PeerTransport,
                    LivePeerChunk::Timeout => return LiveExit::PeerTimeout,
                }
            }
        };
        for (offset, &byte) in chunk.iter().enumerate() {
            if !live_frame_room(buffer.len(), MAX_FRAME) {
                return LiveExit::InvalidFrame;
            }
            if !live_frame_delimiter(byte) {
                buffer.push(byte);
                continue;
            }
            let Ok(frame) = serde_json::from_slice::<Frame>(&buffer) else {
                return LiveExit::InvalidFrame;
            };
            buffer.clear();
            if !exact_ownership_token(&destination.token, Some(&frame.owner)) {
                return LiveExit::InvalidFrame;
            }
            if matches!(frame.control, Some(Control::Retired)) {
                // A retirement control is terminal and carries no data.
                // The old exact lease need no longer be live at this point.
                destination.authority.revoke();
                if !live_retirement_shape(
                    frame.fragment.is_some(),
                    frame.head_changed,
                    offset,
                    chunk.len(),
                ) || !host.coordinator().is_ready()
                {
                    return LiveExit::InvalidFrame;
                }
                let observed = tokio::time::timeout(LIVE_ADMISSION_DEADLINE, stream.next()).await;
                return match live_peer_chunk(observed, false) {
                    LivePeerChunk::End => LiveExit::CleanRetirement,
                    LivePeerChunk::PartialFrame | LivePeerChunk::Data(_) => LiveExit::InvalidFrame,
                    LivePeerChunk::Transport => LiveExit::PeerTransport,
                    LivePeerChunk::Timeout => LiveExit::PeerTimeout,
                };
            }
            if !confirm_peer(host, &destination).await {
                return LiveExit::AuthorityUnavailable;
            }
            if let Some(Control::Lagged(count)) = frame.control {
                if !live_lag_shape(frame.fragment.is_some(), frame.head_changed, count) {
                    return LiveExit::InvalidFrame;
                }
                publisher.lagged(count);
            }
            if frame.head_changed {
                let Some(updates) = host.updates().upgrade() else {
                    return LiveExit::HeadUnavailable;
                };
                if !updates.notify_owned_head(&destination.token.agent_id, &destination.authority) {
                    return LiveExit::AuthorityUnavailable;
                }
            }
            if let Some(fragment) = frame.fragment {
                if !live_fragment_allowed(
                    fragment.agent_id.as_str(),
                    destination.token.agent_id.as_str(),
                    fragment.delta.len(),
                ) {
                    return LiveExit::InvalidFrame;
                }
                publisher.publish(fragment, destination.authority.clone());
            }
        }
    }
}

// formal: core — Renew the exact captured owner only with the bounded observation and a ready coordinator. | relay_live_policy::live_renewal_deadline
async fn confirm_peer(host: &impl LiveRelayHost, destination: &LiveDestination) -> bool {
    let started = Instant::now();
    let Ok(remaining) = bounded(
        host.coordinator()
            .store
            .live_lease_remaining_ms(&destination.token),
    )
    .await
    else {
        return false;
    };
    // Time spent in the read consumes the shorter owner/member allowance.
    let deadline = started.checked_add(Duration::from_millis(remaining));
    let ready = deadline.is_some() && host.coordinator().is_ready();
    live_renewal_deadline(deadline, ready)
        .is_some_and(|deadline| destination.authority.renew_until(deadline).is_ok())
}

// formal: core — Classify retirement from whether the native lane has buffered items. | relay_live_policy::live_retirement_exit
fn retirement(lane: &AgentLiveSubscription) -> LiveExit {
    live_retirement_exit(lane.is_empty())
}

// formal: core — Bind the execution Agent and exact control option before exposing the original live stream. | relay_live_policy::live_observation_scope
pub async fn serve(
    host: &impl LiveRelayHost,
    agent: String,
    query: Option<String>,
    headers: HeaderMap,
) -> Response {
    let refused = |reason| {
        let response = host.unavailable();
        if let Some(request_id) = host.peer_live_request_id(&headers) {
            record_peer_live_response(request_id, "owner", response.status(), reason);
        }
        response
    };
    let Some(authority) = execution_authority() else {
        return refused(Refusal::ExecutionAuthorityMissing);
    };
    if !live_observation_scope(&agent, Some(authority.token.agent_id.as_str())) {
        return refused(Refusal::AuthorityChanged(AuthorityCheck::ExecutionAgent));
    }
    let Some(updates) = host.updates().upgrade() else {
        return refused(Refusal::LiveUpdatesUnavailable);
    };
    let subscription = updates.subscribe_local(&authority.token.agent_id);
    let heads = updates.subscribe_local_head(&authority.token.agent_id);
    let control_enabled = live_control_query(query.as_deref());
    let stream = futures_util::stream::unfold(
        Some((subscription, heads, authority)),
        move |state| async move {
            let (mut subscription, mut heads, authority) = state?;
            let mut frame = Frame {
                owner: authority.token.clone(),
                fragment: None,
                head_changed: false,
                control: None,
            };
            tokio::select! {
                biased;
                _ = authority.revoked() => {
                    let exit = retirement(&subscription);
                    tracing::debug!(
                        target: "cma::agent_manager::relay::live",
                        agent = %authority.token.agent_id,
                        owner_epoch = authority.token.epoch,
                        reason = ?exit,
                        "Agent live relay owner exited"
                    );
                    if !live_retirement_notice(control_enabled, exit) {
                        return None;
                    }
                    frame.control = Some(Control::Retired);
                    return Some((encode(&frame)?, None));
                }
                next = heads.recv() => { next.ok()?; frame.head_changed = true; }
                next = subscription.recv() => {
                    match lane_action(next, &authority.token, control_enabled) {
                        LiveLaneAction::Publish(fragment) => frame.fragment = Some((*fragment).clone()),
                        LiveLaneAction::Gap => frame.control = Some(Control::Lagged(1)),
                        LiveLaneAction::Lagged(count) => frame.control = Some(Control::Lagged(count)),
                        LiveLaneAction::Stop => return None,
                    }
                }
                _ = tokio::time::sleep(Duration::from_secs(1)) => (),
            }
            if !authority.is_current() {
                return None;
            }
            Some((encode(&frame)?, Some((subscription, heads, authority))))
        },
    );
    (
        [
            ("content-type", "application/x-ndjson"),
            ("cache-control", "no-store"),
        ],
        Body::from_stream(stream),
    )
        .into_response()
}

// formal: core — Encode the original frame and append the delimiter within its byte cap. | relay_live_policy::live_frame_room
fn encode(frame: &Frame) -> Option<Result<Vec<u8>, std::io::Error>> {
    let mut bytes = serde_json::to_vec(frame).ok()?;
    if !live_frame_room(bytes.len(), MAX_FRAME) {
        return None;
    }
    bytes.push(b'\n');
    Some(Ok(bytes))
}
