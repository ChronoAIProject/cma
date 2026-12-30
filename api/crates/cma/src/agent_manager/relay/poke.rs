//! Post-commit scheduler hints for the current shard owner.
use super::{authentication::Authentication, peer_client, Relay, WorkKind};
use crate::agent_lifecycle::LifecycleDrain;
use crate::agent_manager::shard_router::DispatchRouting;
use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use layer2_core::{
    agent_ownership::{Member, OwnershipToken},
    operation_keys::pool_shard_id,
    sandbox_shard_id,
    warm_pool::WarmPoolLane,
    AgentId, SandboxId,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{
    sync::{Notify, Semaphore},
    time::Instant,
};

mod inbound;
mod prepared_relay;
mod prepared_wake;
mod reconcile;
mod runtime_update_wake;
#[cfg(test)]
pub(super) use prepared_relay::MAX_RELAY_ATTEMPTS;
pub(super) use prepared_relay::{serve_prepared, PREPARED_PATH};
pub(crate) use prepared_wake::PreparedPickup;
pub(super) use reconcile::{serve_reconcile, RECONCILE_PATH};
pub(super) use runtime_update_wake::{serve_runtime_update, RUNTIME_UPDATE_PATH};
pub(crate) use runtime_update_wake::{RuntimeUpdateAdmissionHint, RuntimeUpdateHandoff};

pub(super) const PATH: &str = "/internal/relay/v1/poke";
const PURPOSE: &str = "relay-poke-v1";
const NETWORK_BUDGET: Duration = Duration::from_millis(90);
const REPEAT_INTERVAL: Duration = Duration::from_millis(100);
const MAX_RECENT: usize = 512;
const MAX_BODY: usize = 32;
const MAX_PENDING: usize = 128;
const MAX_PER_PEER: usize = 16;
const MAX_CONCURRENT: usize = 8;
const INBOUND_LIMIT: usize = 16;

impl WorkKind {
    // Generic `/poke` hints must not wake `PreparedBuffer`: prepared consumptions
    // arrive on `/internal/relay/v1/prepared` and local cutovers notify their lane directly.
    const ALL: [Self; 5] = [
        Self::Sandbox,
        Self::Workspace,
        Self::Agent,
        Self::Outbox,
        Self::WarmPool,
    ];
}

#[derive(Clone)]
pub(crate) struct WakeAfterCommit {
    routing: DispatchRouting,
    local: String,
    lanes: [Arc<Notify>; 6],
    command_admitted: Arc<std::sync::OnceLock<Arc<Notify>>>,
    reconciliation: Arc<Notify>,
    peer: Option<Arc<Peer>>,
    valkey: Arc<std::sync::OnceLock<cma_kit_redis::WakePublisher>>,
    prepared: Arc<prepared_wake::PreparedHandoff>,
    runtime_updates: Arc<RuntimeUpdateHandoff>,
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
    queue: Mutex<Queue<PokeKey>>,
    reconcile_queue: Mutex<Queue<Target>>,
    outbound: Semaphore,
    inbound: Semaphore,
}

type Target = (String, u16);
type PokeKey = (String, u16, inbound::PokeKind);

struct Queue<K = Target> {
    pending: BTreeSet<K>,
    recent: BTreeMap<K, Instant>,
}

impl<K> Default for Queue<K> {
    fn default() -> Self {
        Self {
            pending: BTreeSet::new(),
            recent: BTreeMap::new(),
        }
    }
}

struct Queued {
    peer: Arc<Peer>,
    key: PokeKey,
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

/// Where a committed wake goes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Routed {
    NoCurrentView,
    NoOwner,
    /// This member owns the bucket.
    Local,
    /// The named peer owns the bucket.
    Peer(String),
    /// Another member owns the bucket and no peer transport is installed.
    Unrouted,
}

impl Routed {
    fn label(&self) -> &'static str {
        match self {
            Self::NoCurrentView => "no_current_view",
            Self::NoOwner => "no_owner",
            Self::Local => "local",
            Self::Peer(_) => "peer",
            Self::Unrouted => "unrouted",
        }
    }
}

impl WakeAfterCommit {
    pub(crate) fn with_lanes(
        routing: DispatchRouting,
        local: String,
        lanes: [Arc<Notify>; 6],
    ) -> Self {
        Self {
            routing,
            local,
            lanes,
            command_admitted: Arc::default(),
            reconciliation: Arc::new(Notify::new()),
            peer: None,
            valkey: Arc::default(),
            prepared: Arc::default(),
            runtime_updates: Arc::default(),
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
        self.route(bucket, kind, || {});
    }

    /// Wake `kind` on the owner of `bucket`. When this member owns it,
    /// `local` runs before the lane is notified.
    fn route(&self, bucket: u16, kind: WorkKind, local: impl FnOnce()) {
        match self.resolve(bucket) {
            Routed::Local => {
                local();
                self.lanes[kind as usize].notify_one();
                record("local");
            }
            Routed::Peer(target) => {
                if let Some(peer) = &self.peer {
                    peer.enqueue(self.clone(), target, bucket, inbound::PokeKind::Lane(kind));
                }
            }
            Routed::NoCurrentView => record("no_current_view"),
            Routed::NoOwner => record("no_owner"),
            Routed::Unrouted => {}
        }
    }

    // formal: blocked — std OnceLock observes the optional Tokio publisher. The kit checks its recipient and shard, and the existing HTTP queue handles the unset publisher. | agent_manager::relay::tests::transport_auth::poke_contracts::command_poke_does_not_rate_limit_sandbox_poke_for_the_same_bucket
    fn enqueue_command(&self, target: String, bucket: u16) {
        match self.valkey.get() {
            Some(publisher) => {
                if let Some(recipient) = cma_kit_redis::AddressPart::parse(&target) {
                    publisher.offer(&recipient, bucket);
                }
            }
            None => {
                if let Some(peer) = &self.peer {
                    peer.enqueue(self.clone(), target, bucket, inbound::PokeKind::Command);
                }
            }
        }
    }

    // formal: blocked — std OnceLock installs the bounded Tokio queue once. The kit checks the subscriber address against the topic grammar. | agent_manager::relay::tests::transport_auth::poke_contracts::valkey_hint_wakes_only_current_discovery_lanes_and_refuses_after_drain
    pub(crate) fn install_valkey(
        &self,
        config: cma_kit_redis::WakeConfig,
    ) -> Option<cma_kit_redis::WakeDriver> {
        self.peer.as_ref()?;
        let recipient = cma_kit_redis::AddressPart::parse(&self.local)?;
        let (publisher, driver) = config.wake_pair(recipient, layer2_core::SHARD_BUCKET_COUNT);
        self.valkey.set(publisher).ok()?;
        Some(driver)
    }

    // formal: blocked — Tokio time and the live routing snapshot supply placement to local_wake, which checks the shard before notification. | agent_manager::relay::tests::transport_auth::poke_contracts::valkey_hint_wakes_only_current_discovery_lanes_and_refuses_after_drain
    pub(crate) fn receive_valkey(&self, event: cma_kit_redis::WakeEvent) {
        let serving = self
            .peer
            .as_ref()
            .filter(|peer| !peer.inbound.is_closed())
            .and_then(|peer| peer.relay.upgrade())
            .is_some_and(|relay| relay.coordinator.is_ready());
        let Some(view) = self.routing.snapshot(Instant::now()) else {
            return;
        };
        if cma_operation_runner::wake_bus::local_wake(event, serving, view.my_assigned_buckets()) {
            self.notify_discovery();
        }
    }

    // formal: blocked — Tokio Notify coalesces the fixed discovery lanes and the registered command lane from std OnceLock. | agent_manager::relay::tests::transport_auth::poke_contracts::valkey_hint_wakes_only_current_discovery_lanes_and_refuses_after_drain
    fn notify_discovery(&self) {
        for kind in WorkKind::ALL {
            self.lanes[kind as usize].notify_one();
        }
        if let Some(wake) = self.command_admitted.get() {
            wake.notify_one();
        }
    }

    /// The current owner of `bucket`, as this member's routing names it.
    fn resolve(&self, bucket: u16) -> Routed {
        let Some(view) = self.routing.snapshot(Instant::now()) else {
            return Routed::NoCurrentView;
        };
        let Some(owner) = view.owner_of(bucket) else {
            return Routed::NoOwner;
        };
        if owner.instance_id == self.local {
            Routed::Local
        } else if self.peer.is_some() {
            Routed::Peer(owner.instance_id.clone())
        } else {
            Routed::Unrouted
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
            reconcile_queue: Mutex::default(),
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
    fn enqueue(
        self: &Arc<Self>,
        wake: WakeAfterCommit,
        target: String,
        bucket: u16,
        kind: inbound::PokeKind,
    ) {
        let key = (target, bucket, kind);
        let now = Instant::now();
        let delay_until = {
            let mut queue = self.queue.lock().unwrap();
            queue.recent.retain(|_, until| *until > now);
            if queue.pending.contains(&key) {
                record("coalesced");
                return;
            }
            let delay_until = match queue.recent.get(&key).copied() {
                Some(until) if matches!(kind, inbound::PokeKind::Lane(WorkKind::WarmPool)) => {
                    Some(until)
                }
                Some(_) => {
                    record("rate_limited");
                    return;
                }
                None => None,
            };
            if queue.pending.len() == MAX_PENDING
                || queue.pending.len() + queue.recent.len() >= MAX_RECENT
                || queue
                    .pending
                    .iter()
                    .filter(|(peer, _, _)| peer == &key.0)
                    .count()
                    == MAX_PER_PEER
            {
                record("queue_full");
                return;
            }
            queue.pending.insert(key.clone());
            delay_until
        };
        let mut request = Queued {
            peer: self.clone(),
            key,
            enqueued_at: now,
            attempted: false,
        };
        if !self.tasks.spawn(async move {
            if let Some(until) = delay_until {
                tokio::time::sleep_until(until).await;
            }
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
    let inbound = match inbound::admit(&relay, request, PATH, MAX_BODY).await {
        Ok(inbound) => inbound,
        Err(status) => return status,
    };
    let Ok(Hint { shard_id }) = serde_json::from_slice(&inbound.body) else {
        return StatusCode::BAD_REQUEST;
    };
    if let Err(status) = inbound.owns(&relay, shard_id).await {
        return status;
    }
    inbound.notify_lanes();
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
