//! Post-commit scheduler hints for the current shard owner.
use super::{authentication::Authentication, peer_client, Relay, WorkKind, PROOF};
use crate::agent_lifecycle::LifecycleDrain;
use crate::agent_manager::shard_router::DispatchRouting;
use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use layer2_core::{
    agent_ownership::{Member, MembershipUpdate, OwnershipToken, PROTOCOL_VERSION},
    operation_keys::pool_shard_id,
    sandbox_shard_id,
    warm_pool::WarmPoolLane,
    AgentId, SandboxId, SHARD_BUCKET_COUNT,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore},
    time::{timeout, Instant},
};

pub(super) const PATH: &str = "/internal/relay/v1/poke";
const PURPOSE: &str = "relay-poke-v1";
const NETWORK_BUDGET: Duration = Duration::from_millis(50);
const REPEAT_INTERVAL: Duration = Duration::from_millis(100);
const MAX_RECENT: usize = 512;
const MAX_BODY: usize = 32;
const MAX_PENDING: usize = 128;
const MAX_PER_PEER: usize = 16;
const MAX_CONCURRENT: usize = 8;
const INBOUND_LIMIT: usize = 16;

impl WorkKind {
    const ALL: [Self; 6] = [
        Self::Sandbox,
        Self::Workspace,
        Self::Agent,
        Self::Outbox,
        Self::WarmPool,
        Self::PreparedBuffer,
    ];
}

#[derive(Clone)]
pub(crate) struct WakeAfterCommit {
    routing: DispatchRouting,
    local: String,
    lanes: [Arc<Notify>; 6],
    peer: Option<Arc<Peer>>,
}

#[cfg(test)]
fn expand_lanes([sandbox, workspace, agent, outbox]: [Arc<Notify>; 4]) -> [Arc<Notify>; 6] {
    [
        sandbox,
        workspace,
        agent,
        outbox,
        Arc::new(Notify::new()),
        Arc::new(Notify::new()),
    ]
}

struct Peer {
    relay: Weak<Relay>,
    authentication: Authentication,
    client: reqwest::Client,
    tasks: LifecycleDrain,
    queue: Mutex<Queue>,
    outbound: Semaphore,
    inbound: Semaphore,
}

type Target = (String, u16);

#[derive(Default)]
struct Queue {
    pending: BTreeSet<Target>,
    recent: BTreeMap<Target, Instant>,
}

struct Queued {
    peer: Arc<Peer>,
    key: Target,
    enqueued_at: Instant,
    attempted: bool,
}

impl Drop for Queued {
    fn drop(&mut self) {
        let mut queue = self.peer.queue.lock().unwrap();
        queue.pending.remove(&self.key);
        if self.attempted {
            queue
                .recent
                .insert(self.key.clone(), Instant::now() + REPEAT_INTERVAL);
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Hint {
    pub(super) shard_id: u16,
}

impl WakeAfterCommit {
    #[cfg(test)]
    pub(crate) fn standalone(
        routing: DispatchRouting,
        local: String,
        lanes: [Arc<Notify>; 4],
    ) -> Self {
        Self::with_lanes(routing, local, expand_lanes(lanes))
    }

    pub(crate) fn with_lanes(
        routing: DispatchRouting,
        local: String,
        lanes: [Arc<Notify>; 6],
    ) -> Self {
        Self {
            routing,
            local,
            lanes,
            peer: None,
        }
    }

    pub(crate) fn lane_notify(&self, kind: WorkKind) -> Arc<Notify> {
        Arc::clone(&self.lanes[kind as usize])
    }

    pub(crate) fn committed(&self, sandbox: &SandboxId, kind: WorkKind) {
        self.committed_bucket(sandbox_shard_id(sandbox.as_str()), kind);
    }

    pub(crate) fn warm_pool_committed(&self, pool_id: &str) {
        self.committed_bucket(pool_shard_id(pool_id), WorkKind::WarmPool);
    }

    pub(crate) fn lane_committed(&self, lane: WarmPoolLane) {
        self.committed_bucket(lane.shard_id(), WorkKind::WarmPool);
    }

    pub(crate) fn prepared_consumed(&self, lane: WarmPoolLane) {
        self.committed_bucket(lane.shard_id(), WorkKind::PreparedBuffer);
    }

    pub(crate) fn outbox_committed(&self, sandbox_id: &str) {
        self.committed_bucket(sandbox_shard_id(sandbox_id), WorkKind::Outbox);
    }

    pub(crate) fn in_flight(&self, sandbox: &SandboxId, kind: WorkKind) {
        self.committed(sandbox, kind);
    }

    pub(crate) fn retirement(
        &self,
        sandbox: &SandboxId,
        outcome: &crate::sandbox::native_retire::RetirementOutcome,
    ) {
        use crate::sandbox::native_retire::RetirementOutcome;
        match outcome {
            RetirementOutcome::Sealed(_) => self.committed(sandbox, WorkKind::Outbox),
            RetirementOutcome::Replayed(_) => self.in_flight(sandbox, WorkKind::Outbox),
            RetirementOutcome::Retired { .. } => {}
        }
    }

    pub(crate) fn committed_bucket(&self, bucket: u16, kind: WorkKind) {
        let Some(view) = self.routing.snapshot(Instant::now()) else {
            record("no_current_view");
            return;
        };
        let Some(owner) = view.owner_of(bucket) else {
            record("no_owner");
            return;
        };
        if owner.instance_id == self.local {
            self.lanes[kind as usize].notify_one();
            record("local");
        } else if let Some(peer) = &self.peer {
            peer.enqueue(self.clone(), owner.instance_id.clone(), bucket);
        }
    }

    pub(super) async fn drain(&self, until: Instant) -> Result<(), String> {
        if let Some(peer) = &self.peer {
            peer.inbound.close();
            peer.outbound.close();
            peer.tasks
                .drain(until.saturating_duration_since(Instant::now()))
                .await
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

impl Relay {
    #[cfg(test)]
    pub(crate) fn install_wake_after_commit(
        self: &Arc<Self>,
        routing: DispatchRouting,
        lanes: [Arc<Notify>; 4],
    ) -> Result<WakeAfterCommit, String> {
        self.install_wake_after_commit_with_lanes(routing, expand_lanes(lanes))
    }

    pub(crate) fn install_wake_after_commit_with_lanes(
        self: &Arc<Self>,
        routing: DispatchRouting,
        lanes: [Arc<Notify>; 6],
    ) -> Result<WakeAfterCommit, String> {
        let mut wake =
            WakeAfterCommit::with_lanes(routing, self.coordinator.instance_id.clone(), lanes);
        wake.peer = Some(Arc::new(Peer {
            relay: Arc::downgrade(self),
            authentication: self.authentication.isolated(),
            client: peer_client()
                .timeout(NETWORK_BUDGET)
                .build()
                .map_err(|_| "peer Poke client is unavailable")?,
            tasks: LifecycleDrain::new(MAX_PENDING),
            queue: Mutex::default(),
            outbound: Semaphore::new(MAX_CONCURRENT),
            inbound: Semaphore::new(INBOUND_LIMIT),
        }));
        self.poke_wake
            .set(wake.clone())
            .map_err(|_| "relay Poke already installed".to_owned())?;
        Ok(wake)
    }
}

impl Peer {
    fn enqueue(self: &Arc<Self>, wake: WakeAfterCommit, target: String, bucket: u16) {
        let key = (target, bucket);
        let now = Instant::now();
        {
            let mut queue = self.queue.lock().unwrap();
            queue.recent.retain(|_, until| *until > now);
            if queue.pending.contains(&key) {
                record("coalesced");
                return;
            }
            if queue.recent.contains_key(&key) {
                record("rate_limited");
                return;
            }
            if queue.pending.len() == MAX_PENDING
                || queue.pending.len() + queue.recent.len() >= MAX_RECENT
                || queue
                    .pending
                    .iter()
                    .filter(|(peer, _)| peer == &key.0)
                    .count()
                    == MAX_PER_PEER
            {
                record("queue_full");
                return;
            }
            queue.pending.insert(key.clone());
        }
        let mut request = Queued {
            peer: self.clone(),
            key,
            enqueued_at: now,
            attempted: false,
        };
        if !self.tasks.spawn(async move {
            let peer = request.peer.clone();
            record(peer.deliver(&wake, &mut request).await);
        }) {
            record("queue_closed");
        }
    }

    async fn deliver(&self, wake: &WakeAfterCommit, request: &mut Queued) -> &'static str {
        let Ok(_permit) = self.outbound.acquire().await else {
            return "closed";
        };
        metrics::histogram!("cma_relay_poke_queue_seconds")
            .record(request.enqueued_at.elapsed().as_secs_f64());
        let (target, bucket) = (&request.key.0, request.key.1);
        if self
            .relay
            .upgrade()
            .is_none_or(|relay| !relay.coordinator.is_ready())
        {
            return "closed";
        }
        let Some(view) = wake.routing.snapshot(Instant::now()) else {
            return "no_current_view";
        };
        let Some(owner) = view
            .owner_of(bucket)
            .filter(|owner| owner.instance_id.as_str() == target.as_str())
        else {
            return "owner_changed";
        };
        if owner.instance_id == wake.local {
            return "owner_changed";
        }
        let body = serde_json::to_vec(&Hint { shard_id: bucket }).expect("serialize Poke");
        let uri = Uri::from_static(PATH);
        let Ok(headers) = self.authentication.signed_headers(
            &wake.local,
            &recipient(owner),
            &Method::POST,
            &uri,
            HeaderMap::new(),
            &body,
        ) else {
            return "signing_failed";
        };

        request.attempted = true;
        metrics::counter!("cma_relay_poke_attempts_total").increment(1);
        let started = Instant::now();
        let result = self
            .client
            .post(format!(
                "{}{PATH}",
                owner.relay_address.trim_end_matches('/')
            ))
            .headers(headers)
            .body(body)
            .send()
            .await;
        metrics::histogram!("cma_relay_poke_network_seconds")
            .record(started.elapsed().as_secs_f64());
        match result {
            Ok(response) if response.status() == StatusCode::NO_CONTENT => "delivered",
            Ok(_) => "refused",
            Err(error) if error.is_timeout() => "network_timeout",
            Err(_) => "network_error",
        }
    }
}

pub(super) async fn serve(State(relay): State<Arc<Relay>>, request: Request) -> StatusCode {
    let Some(wake) = relay.poke_wake.get() else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let Some(peer) = &wake.peer else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    if !relay.coordinator.is_ready() || peer.inbound.is_closed() {
        return StatusCode::SERVICE_UNAVAILABLE;
    }

    let Ok(_permit) = peer.inbound.try_acquire() else {
        record("receiver_full");
        return StatusCode::TOO_MANY_REQUESTS;
    };
    let (parts, body) = request.into_parts();
    if parts
        .uri
        .path_and_query()
        .is_none_or(|uri| uri.as_str() != PATH)
        || parts.headers.get_all(PROOF).iter().count() != 1
    {
        return StatusCode::FORBIDDEN;
    }
    let Some(proof) = parts
        .headers
        .get(PROOF)
        .and_then(|value| value.to_str().ok())
    else {
        return StatusCode::FORBIDDEN;
    };
    let Ok(Ok(body)) = timeout(NETWORK_BUDGET, to_bytes(body, MAX_BODY)).await else {
        return StatusCode::PAYLOAD_TOO_LARGE;
    };
    let Ok(proof) =
        peer.authentication
            .verify(proof, &parts.method, &parts.uri, &parts.headers, &body)
    else {
        return StatusCode::FORBIDDEN;
    };
    let Ok(Hint { shard_id }) = serde_json::from_slice(&body) else {
        return StatusCode::BAD_REQUEST;
    };
    if shard_id >= SHARD_BUCKET_COUNT {
        return StatusCode::BAD_REQUEST;
    }

    let now = Instant::now();
    let membership = relay.coordinator.subscribe_membership();
    let sender_is_live = match &*membership.borrow() {
        MembershipUpdate::Confirmed(view) if now < view.valid_until => {
            let elapsed = i64::try_from(
                now.saturating_duration_since(view.sample_started_at)
                    .as_millis(),
            )
            .unwrap_or(i64::MAX);
            let membership_now = view.membership.now_ms.saturating_add(elapsed);
            view.membership.members.iter().any(|member| {
                member.instance_id == proof.sender
                    && member.instance_id != wake.local
                    && !member.draining
                    && member.protocol == PROTOCOL_VERSION
                    && member.is_live(membership_now)
            })
        }
        _ => false,
    };
    if !sender_is_live {
        return StatusCode::FORBIDDEN;
    }
    let Some(view) = wake.routing.snapshot(now) else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let Some(owner) = view
        .owner_of(shard_id)
        .filter(|owner| owner.instance_id == wake.local)
    else {
        return StatusCode::CONFLICT;
    };
    if proof.owner != recipient(owner) {
        return StatusCode::FORBIDDEN;
    }
    for kind in WorkKind::ALL {
        wake.lanes[kind as usize].notify_one();
    }
    record("accepted");
    StatusCode::NO_CONTENT
}

pub(super) fn recipient(member: &Member) -> OwnershipToken {
    OwnershipToken {
        agent_id: AgentId(PURPOSE.into()),
        instance_id: member.instance_id.clone(),
        protocol: member.protocol,
        epoch: 0,
    }
}

fn record(result: &'static str) {
    metrics::counter!("cma_relay_poke_total", "result" => result).increment(1);
}

#[cfg(test)]
impl WakeAfterCommit {
    pub(in crate::agent_manager::relay) fn fixture_view(
        &self,
    ) -> Option<Arc<crate::agent_manager::shard_router::ShardView>> {
        self.routing.snapshot(Instant::now())
    }

    pub(in crate::agent_manager::relay) async fn hold_fixture_outbound(
        &self,
    ) -> tokio::sync::SemaphorePermit<'_> {
        self.peer
            .as_ref()
            .unwrap()
            .outbound
            .acquire_many(MAX_CONCURRENT as u32)
            .await
            .unwrap()
    }

    pub(in crate::agent_manager::relay) fn fixture_poke_state(
        &self,
        target: &str,
        bucket: u16,
    ) -> (bool, Option<Instant>) {
        let queue = self.peer.as_ref().unwrap().queue.lock().unwrap();
        let key = (target.into(), bucket);
        (
            queue.pending.contains(&key),
            queue.recent.get(&key).copied(),
        )
    }
}
