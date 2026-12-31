//! Dedicated signed reconciliation wake routed to a Sandbox's current owner.
//!
//! Unlike the shared bucket Poke, this route wakes only the Sandbox reconciler
//! on the shard owner without stirring unrelated worker lanes.
use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use cma_conversation_service::reconcile_wake_policy::{
    reconcile_admission, reconcile_peer_full, reconcile_wake_owner, ReconcileAdmission, ReconcileOwner,
};
use cma_conversation_service::scheduler_pickup::queue_backoff_pending;
use layer2_core::{sandbox_shard_id, SandboxId};
use tokio::{sync::Notify, time::Instant};

use super::{
    inbound, recipient, Hint, Peer, Routed, Target, WakeAfterCommit, MAX_BODY, MAX_PENDING,
    MAX_PER_PEER, MAX_RECENT, REPEAT_INTERVAL,
};
use crate::agent_manager::relay::Relay;

pub(in crate::agent_manager::relay) const RECONCILE_PATH: &str = "/internal/relay/v1/reconcile";

struct QueuedReconcile {
    peer: Arc<Peer>,
    key: Target,
    enqueued_at: Instant,
    attempted: bool,
}

impl Drop for QueuedReconcile {
    fn drop(&mut self) {
        let mut queue = self.peer.reconcile_queue.lock().unwrap();
        queue.pending.remove(&self.key);
        if self.attempted {
            queue
                .recent
                .insert(self.key.clone(), Instant::now() + REPEAT_INTERVAL);
        }
    }
}

impl WakeAfterCommit {
    pub(crate) fn reconciliation_wake(&self) -> Arc<Notify> {
        Arc::clone(&self.reconciliation)
    }

    pub(crate) fn reconciliation_committed(&self, sandbox: &SandboxId) {
        self.reconciliation_bucket(sandbox_shard_id(sandbox.as_str()));
    }

    pub(crate) fn reconciliation_bucket(&self, bucket: u16) {
        match self.resolve(bucket) {
            Routed::Local => {
                self.reconciliation.notify_one();
                record_reconcile("local");
            }
            Routed::Peer(target) => {
                if let Some(peer) = &self.peer {
                    peer.enqueue_reconcile(self.clone(), target, bucket);
                }
            }
            Routed::NoCurrentView => record_reconcile("no_current_view"),
            Routed::NoOwner => record_reconcile("no_owner"),
            Routed::Unrouted => {}
        }
    }
}

impl Peer {
    fn enqueue_reconcile(self: &Arc<Self>, wake: WakeAfterCommit, target: String, bucket: u16) {
        let key = (target, bucket);
        let now = Instant::now();
        {
            let mut queue = self.reconcile_queue.lock().unwrap();
            queue.recent.retain(|_, until| {
                queue_backoff_pending(until.checked_duration_since(now).map(|time| time.as_nanos()))
            });
            let pending_key = queue.pending.contains(&key);
            let recent_key = !pending_key && queue.recent.contains_key(&key);
            match reconcile_admission(
                pending_key,
                recent_key,
                queue.pending.len(),
                queue.recent.len(),
                MAX_PENDING,
                MAX_RECENT,
            ) {
                ReconcileAdmission::Coalesced => {
                    record_reconcile("coalesced");
                    return;
                }
                ReconcileAdmission::RateLimited => {
                    record_reconcile("rate_limited");
                    return;
                }
                ReconcileAdmission::Full => {
                    record_reconcile("queue_full");
                    return;
                }
                ReconcileAdmission::CheckPeer => {}
            }
            if reconcile_peer_full(
                queue.pending.iter().filter(|(peer, _)| peer == &key.0).count(),
                MAX_PER_PEER,
            ) {
                record_reconcile("queue_full");
                return;
            }
            queue.pending.insert(key.clone());
        }
        let mut request = QueuedReconcile {
            peer: self.clone(),
            key,
            enqueued_at: now,
            attempted: false,
        };
        if !self.tasks.spawn(async move {
            let peer = request.peer.clone();
            record_reconcile(peer.deliver_reconcile(&wake, &mut request).await);
        }) {
            record_reconcile("queue_closed");
        }
    }

    async fn deliver_reconcile(
        &self,
        wake: &WakeAfterCommit,
        request: &mut QueuedReconcile,
    ) -> &'static str {
        let Ok(_permit) = self.outbound.acquire().await else {
            return "closed";
        };
        metrics::histogram!("cma_relay_reconcile_queue_seconds")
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
        let Some(owner) = view.owner_of(bucket) else {
            return "owner_changed";
        };
        match reconcile_wake_owner(&owner.instance_id, &wake.local, target) {
            ReconcileOwner::Local => {
                wake.reconciliation.notify_one();
                return "owner_is_local";
            }
            ReconcileOwner::Changed => return "owner_changed",
            ReconcileOwner::QueuedPeer => {}
        }
        let body =
            serde_json::to_vec(&Hint { shard_id: bucket }).expect("serialize reconciliation wake");
        let uri = Uri::from_static(RECONCILE_PATH);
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
        metrics::counter!("cma_relay_reconcile_attempts_total").increment(1);
        let started = Instant::now();
        let result = self
            .client
            .post(format!(
                "{}{RECONCILE_PATH}",
                owner.relay_address.trim_end_matches('/')
            ))
            .headers(headers)
            .body(body)
            .send()
            .await;
        metrics::histogram!("cma_relay_reconcile_network_seconds")
            .record(started.elapsed().as_secs_f64());
        match result {
            Ok(response) if response.status() == StatusCode::NO_CONTENT => "delivered",
            Ok(_) => "refused",
            Err(error) if error.is_timeout() => "network_timeout",
            Err(_) => "network_error",
        }
    }
}

pub(in crate::agent_manager::relay) async fn serve_reconcile(
    State(relay): State<Arc<Relay>>,
    request: Request,
) -> StatusCode {
    let inbound = match inbound::admit(&relay, request, RECONCILE_PATH, MAX_BODY).await {
        Ok(inbound) => inbound,
        Err(status) => return status,
    };
    let Ok(Hint { shard_id }) = serde_json::from_slice(&inbound.body) else {
        return StatusCode::BAD_REQUEST;
    };
    if let Err(status) = inbound.owns(&relay, shard_id).await {
        return status;
    }
    inbound.wake.reconciliation.notify_one();
    record_reconcile("accepted");
    StatusCode::NO_CONTENT
}

fn record_reconcile(result: &'static str) {
    metrics::counter!("cma_relay_reconcile_wake_total", "result" => result).increment(1);
}

#[cfg(test)]
impl WakeAfterCommit {
    pub(in crate::agent_manager::relay) fn fixture_reconcile_state(
        &self,
        target: &str,
        bucket: u16,
    ) -> (bool, Option<Instant>) {
        let queue = self.peer.as_ref().unwrap().reconcile_queue.lock().unwrap();
        let key = (target.into(), bucket);
        (
            queue.pending.contains(&key),
            queue.recent.get(&key).copied(),
        )
    }
}
