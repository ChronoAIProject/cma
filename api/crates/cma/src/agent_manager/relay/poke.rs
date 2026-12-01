//! Post-commit scheduler hints for the current shard owner.
use super::{authentication::Authentication, peer_client, Relay, PROOF};
use crate::agent_lifecycle::LifecycleDrain;
use crate::agent_manager::shard_router::DispatchRouting;
use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use layer2_core::{
    agent_ownership::{Member, MembershipUpdate, OwnershipToken, PROTOCOL_VERSION},
    sandbox_shard_id, AgentId, SandboxId, SHARD_BUCKET_COUNT,
};
use std::{
    collections::BTreeSet,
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
const MAX_BODY: usize = 32;
const MAX_PENDING: usize = 128;
const MAX_PER_PEER: usize = 16;
const MAX_CONCURRENT: usize = 8;
const INBOUND_LIMIT: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum WorkKind {
    Sandbox = 0,
    Workspace = 1,
    Agent = 2,
    Outbox = 3,
}

impl WorkKind {
    const ALL: [Self; 4] = [Self::Sandbox, Self::Workspace, Self::Agent, Self::Outbox];
}

#[derive(Clone)]
pub(crate) struct WakeAfterCommit {
    routing: DispatchRouting,
    local: String,
    lanes: [Arc<Notify>; 4],
    peer: Option<Arc<Peer>>,
}

struct Peer {
    relay: Weak<Relay>,
    authentication: Authentication,
    client: reqwest::Client,
    tasks: LifecycleDrain,
    pending: Mutex<BTreeSet<(String, u16)>>,
    outbound: Semaphore,
    inbound: Semaphore,
}

struct Queued {
    peer: Arc<Peer>,
    key: (String, u16),
}

impl Drop for Queued {
    fn drop(&mut self) {
        self.peer.pending.lock().unwrap().remove(&self.key);
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Hint {
    shard_id: u16,
}

impl WakeAfterCommit {
    pub(crate) fn standalone(
        routing: DispatchRouting,
        local: String,
        lanes: [Arc<Notify>; 4],
    ) -> Self {
        Self {
            routing,
            local,
            lanes,
            peer: None,
        }
    }

    pub(crate) fn committed(&self, sandbox: &SandboxId, kind: WorkKind) {
        self.committed_bucket(sandbox_shard_id(sandbox.as_str()), kind);
    }

    pub(crate) fn in_flight(&self, sandbox: &SandboxId, kind: WorkKind) {
        self.committed(sandbox, kind);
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

    pub(crate) fn in_flight_bucket(&self, bucket: u16, kind: WorkKind) {
        self.committed_bucket(bucket, kind);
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
    pub(crate) fn install_wake_after_commit(
        self: &Arc<Self>,
        routing: DispatchRouting,
        lanes: [Arc<Notify>; 4],
    ) -> Result<WakeAfterCommit, String> {
        let mut wake =
            WakeAfterCommit::standalone(routing, self.coordinator.instance_id.clone(), lanes);
        wake.peer = Some(Arc::new(Peer {
            relay: Arc::downgrade(self),
            authentication: self.authentication.isolated(),
            client: peer_client()
                .timeout(NETWORK_BUDGET)
                .build()
                .map_err(|_| "peer Poke client is unavailable")?,
            tasks: LifecycleDrain::new(MAX_PENDING),
            pending: Mutex::default(),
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
        {
            let mut pending = self.pending.lock().unwrap();
            if pending.contains(&key) {
                record("coalesced");
                return;
            }
            if pending.len() == MAX_PENDING
                || pending.iter().filter(|(peer, _)| peer == &key.0).count() == MAX_PER_PEER
            {
                record("queue_full");
                return;
            }
            pending.insert(key.clone());
        }
        let request = Queued {
            peer: self.clone(),
            key,
        };
        if !self.tasks.spawn(async move {
            let (target, bucket) = &request.key;
            let result = request.peer.deliver(&wake, target, *bucket).await;
            record(result);
        }) {
            record("queue_closed");
        }
    }

    async fn deliver(&self, wake: &WakeAfterCommit, target: &str, bucket: u16) -> &'static str {
        let Ok(_permit) = self.outbound.acquire().await else {
            return "closed";
        };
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
            .filter(|owner| owner.instance_id == target)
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

fn recipient(member: &Member) -> OwnershipToken {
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
pub(super) mod tests {
    use super::*;
    use crate::agent_manager::{
        relay::tests::{cluster, Instance},
        shard_router::ShardRouter,
    };
    use futures_util::FutureExt as _;

    pub(in crate::agent_manager::relay) type Lanes = [Arc<Notify>; 4];

    pub(in crate::agent_manager::relay) async fn configure(
        instance: &Instance,
    ) -> (WakeAfterCommit, Lanes) {
        let coordinator = instance.coordinator.clone();
        coordinator.maintain().await.unwrap();
        let router = Arc::new(ShardRouter::new(coordinator.instance_id.clone()));
        let updates = coordinator.subscribe_membership();
        router
            .replace_membership(&updates.borrow(), Instant::now())
            .unwrap();
        let lanes = std::array::from_fn(|_| Arc::new(Notify::new()));
        let wake = instance
            .relay
            .install_wake_after_commit(DispatchRouting::new(coordinator, router), lanes.clone())
            .unwrap();
        (wake, lanes)
    }

    #[tokio::test]
    async fn signed_poke_wakes_remote_lanes() {
        let (_, replicas) = cluster(2).await;
        let (sender, sender_lanes) = configure(&replicas[0]).await;
        let (receiver, receiver_lanes) = configure(&replicas[1]).await;
        let target = receiver.routing.snapshot(Instant::now()).unwrap();
        let bucket = target.my_assigned_buckets()[0];
        let owner = target.owner_of(bucket).unwrap();
        sender.committed_bucket(bucket, WorkKind::Sandbox);
        for lane in &receiver_lanes {
            timeout(Duration::from_secs(1), lane.notified())
                .await
                .unwrap();
        }
        assert!(sender_lanes
            .iter()
            .all(|lane| lane.notified().now_or_never().is_none()));

        let probe = |body: &[u8], proof: OwnershipToken| {
            let headers = replicas[0]
                .relay
                .authentication
                .signed_headers(
                    &sender.local,
                    &proof,
                    &Method::POST,
                    &Uri::from_static(PATH),
                    HeaderMap::new(),
                    body,
                )
                .unwrap();
            (
                peer_client()
                    .build()
                    .unwrap()
                    .post(format!("{}{PATH}", replicas[1].address))
                    .headers(headers),
                body.to_vec(),
            )
        };
        let body = serde_json::to_vec(&Hint { shard_id: bucket }).unwrap();
        let mut wrong = recipient(owner);
        wrong.instance_id = sender.local.clone();
        let bad_bucket = serde_json::to_vec(&Hint {
            shard_id: SHARD_BUCKET_COUNT,
        })
        .unwrap();
        for (body, proof, expected) in [
            (body.as_slice(), wrong, StatusCode::FORBIDDEN),
            (
                bad_bucket.as_slice(),
                recipient(owner),
                StatusCode::BAD_REQUEST,
            ),
            (b"{}", recipient(owner), StatusCode::BAD_REQUEST),
        ] {
            let (request, payload) = probe(body, proof);
            let response = request.body(payload).send().await.unwrap();
            assert_eq!(response.status(), expected);
            assert!(receiver_lanes
                .iter()
                .all(|lane| lane.notified().now_or_never().is_none()));
        }
        let (request, payload) = probe(&body, recipient(owner));
        let request = request.body(payload);
        let replay = request.try_clone().unwrap();
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
        assert_eq!(replay.send().await.unwrap().status(), StatusCode::FORBIDDEN);
        for lane in &receiver_lanes {
            assert!(lane.notified().now_or_never().is_some());
            assert!(lane.notified().now_or_never().is_none());
        }
    }
}
