//! Bounded, owner-routed admission wake keyed by Sandbox and request ID.
//!
//! Unlike the bucket-only sweep wake, this route hands the exact queued manual
//! update `(sandbox_id, request_id)` directly to the shard owner's reconciler
//! so admission does not wait on a busy or backed-off paginated sweep.
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use cma_conversation_service::runtime_update_wake_policy::{
    local_runtime_wake, outbound_runtime_wake, queued_runtime_wake_target, runtime_wake_hint_valid,
    runtime_wake_reply, LocalWake, OpenRuntimeUpdate, RuntimeWakeReply,
};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
    sandbox::{Sandbox, SandboxStatus},
    sandbox_shard_id, SandboxId,
};
use tokio::{sync::Notify, time::Instant};

use super::{inbound, recipient, Peer, Routed, WakeAfterCommit, MAX_PENDING, MAX_PER_PEER};
use crate::agent_manager::relay::Relay;

pub(in crate::agent_manager::relay) const RUNTIME_UPDATE_PATH: &str =
    "/internal/relay/v1/reconcile-runtime-update";
const MAX_RUNTIME_UPDATE_BODY: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RuntimeUpdateAdmissionHint {
    pub sandbox_id: SandboxId,
    pub request_id: String,
}

#[derive(Default)]
struct HeldUpdates {
    queue: VecDeque<RuntimeUpdateAdmissionHint>,
    seen: BTreeSet<(SandboxId, String)>,
}

type OutboundKey = (String, SandboxId, String);

#[derive(Default)]
pub(crate) struct RuntimeUpdateHandoff {
    held: Mutex<HeldUpdates>,
    wake: Arc<Notify>,
    outbound: Mutex<BTreeSet<OutboundKey>>,
}

impl RuntimeUpdateHandoff {
    pub(crate) fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    pub(crate) fn enqueue_local(&self, hint: RuntimeUpdateAdmissionHint) -> bool {
        if !valid_hint(&hint) {
            return false;
        }
        let key = (hint.sandbox_id.clone(), hint.request_id.clone());
        {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            match local_runtime_wake(held.seen.contains(&key), held.queue.len()) {
                LocalWake::AlreadyQueued => {}
                LocalWake::Full => return false,
                LocalWake::Insert => {
                    held.seen.insert(key);
                    held.queue.push_back(hint);
                }
            }
        }
        self.wake.notify_one();
        true
    }

    pub(crate) fn drain(&self) -> Vec<RuntimeUpdateAdmissionHint> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.seen.clear();
        held.queue.drain(..).collect()
    }
}

pub(crate) fn runtime_update_request_id(sandbox: &Sandbox) -> Option<String> {
    let open = sandbox.open_runtime_update_request().map(|request| OpenRuntimeUpdate {
        target_version: request.target_version.as_str(),
        automatic: request.automatic,
        started: request.started_at.is_some(),
        failed: request.failure.is_some(),
    });
    let target = queued_runtime_wake_target(open).or_else(|| {
        sandbox
            .pending_followup_update()
            .filter(|_| sandbox.status == SandboxStatus::Active)
    })?;
    Some(DeterministicKeyTree::ingress_scope_key(
        sandbox.owner.as_str(),
        "sandbox-maintenance-image-update",
        &format!("{}:{}:{target}", sandbox.id.as_str(), sandbox.revision),
    ))
}

fn valid_hint(hint: &RuntimeUpdateAdmissionHint) -> bool {
    runtime_wake_hint_valid(hint.sandbox_id.as_str(), &hint.request_id)
}

struct QueuedRuntimeUpdate {
    handoff: Arc<RuntimeUpdateHandoff>,
    key: OutboundKey,
    enqueued_at: Instant,
}

impl Drop for QueuedRuntimeUpdate {
    fn drop(&mut self) {
        self.handoff
            .outbound
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
    }
}

impl WakeAfterCommit {
    pub(crate) fn runtime_update_handoff(&self) -> Arc<RuntimeUpdateHandoff> {
        Arc::clone(&self.runtime_updates)
    }

    pub(crate) fn runtime_update_committed(&self, sandbox: &Sandbox) {
        let Some(request_id) = runtime_update_request_id(sandbox) else {
            self.reconciliation_committed(&sandbox.id);
            return;
        };
        let hint = RuntimeUpdateAdmissionHint {
            sandbox_id: sandbox.id.clone(),
            request_id,
        };
        let bucket = sandbox_shard_id(sandbox.id.as_str());
        match self.resolve(bucket) {
            Routed::Local => {
                if self.runtime_updates.enqueue_local(hint) {
                    record_direct("local");
                } else {
                    record_direct("handoff_full");
                    self.reconciliation_committed(&sandbox.id);
                }
            }
            Routed::Peer(target) => {
                if let Some(peer) = &self.peer {
                    peer.enqueue_runtime_update(self.clone(), target, hint);
                }
            }
            Routed::NoCurrentView => {
                record_direct("no_current_view");
                self.reconciliation_committed(&sandbox.id);
            }
            Routed::NoOwner => {
                record_direct("no_owner");
                self.reconciliation_committed(&sandbox.id);
            }
            Routed::Unrouted => {
                self.reconciliation_committed(&sandbox.id);
            }
        }
    }
}

impl Peer {
    fn enqueue_runtime_update(
        self: &Arc<Self>,
        wake: WakeAfterCommit,
        target: String,
        hint: RuntimeUpdateAdmissionHint,
    ) {
        let key = (target, hint.sandbox_id.clone(), hint.request_id.clone());
        let now = Instant::now();
        {
            let mut outbound = wake
                .runtime_updates
                .outbound
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let pending = outbound.contains(&key);
            let count = if pending { 0 } else { outbound.len() };
            let admission = outbound_runtime_wake(pending, count, MAX_PENDING);
            if admission == LocalWake::AlreadyQueued {
                record_direct("coalesced");
                return;
            }
            if admission == LocalWake::Full
                || outbound_runtime_wake(
                    false,
                    outbound.iter().filter(|(peer, _, _)| peer == &key.0).count(),
                    MAX_PER_PEER,
                ) == LocalWake::Full
            {
                record_direct("queue_full");
                drop(outbound);
                wake.reconciliation_committed(&hint.sandbox_id);
                return;
            }
            outbound.insert(key.clone());
        }
        let peer = Arc::clone(self);
        let guard = QueuedRuntimeUpdate {
            handoff: Arc::clone(&wake.runtime_updates),
            key,
            enqueued_at: now,
        };
        let fallback_wake = wake.clone();
        let fallback_sandbox = hint.sandbox_id.clone();
        if !self.tasks.spawn(async move {
            let outcome = peer.deliver_runtime_update(&wake, &guard, hint).await;
            record_direct(outcome);
        }) {
            record_direct("queue_closed");
            fallback_wake.reconciliation_committed(&fallback_sandbox);
        }
    }

    async fn deliver_runtime_update(
        &self,
        wake: &WakeAfterCommit,
        guard: &QueuedRuntimeUpdate,
        hint: RuntimeUpdateAdmissionHint,
    ) -> &'static str {
        let Ok(_permit) = self.outbound.acquire().await else {
            return "closed";
        };
        metrics::histogram!("cma_relay_runtime_update_queue_seconds")
            .record(guard.enqueued_at.elapsed().as_secs_f64());
        if self
            .relay
            .upgrade()
            .is_none_or(|relay| !relay.coordinator.is_ready())
        {
            return "closed";
        }
        let bucket = sandbox_shard_id(hint.sandbox_id.as_str());
        let Some(view) = wake.routing.snapshot(Instant::now()) else {
            return "no_current_view";
        };
        let Some(owner) = view.owner_of(bucket) else {
            return "owner_changed";
        };
        if owner.instance_id == wake.local {
            if !wake.runtime_updates.enqueue_local(hint.clone()) {
                wake.reconciliation_committed(&hint.sandbox_id);
            }
            return "owner_is_local";
        }
        let body = serde_json::to_vec(&hint).expect("serialize runtime update admission hint");
        let uri = Uri::from_static(RUNTIME_UPDATE_PATH);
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
        metrics::counter!("cma_relay_runtime_update_attempts_total").increment(1);
        let started = Instant::now();
        let result = self
            .client
            .post(format!(
                "{}{RUNTIME_UPDATE_PATH}",
                owner.relay_address.trim_end_matches('/')
            ))
            .headers(headers)
            .body(body)
            .send()
            .await;
        metrics::histogram!("cma_relay_runtime_update_network_seconds")
            .record(started.elapsed().as_secs_f64());
        match result {
            Ok(response) => match runtime_wake_reply(response.status().as_u16()) {
                RuntimeWakeReply::Delivered => "delivered",
                RuntimeWakeReply::Reconcile => {
                    wake.reconciliation_committed(&hint.sandbox_id);
                    "fallback_not_found"
                }
                RuntimeWakeReply::Refused => "refused",
            },
            Err(error) if error.is_timeout() => "network_timeout",
            Err(_) => "network_error",
        }
    }
}

pub(in crate::agent_manager::relay) async fn serve_runtime_update(
    State(relay): State<Arc<Relay>>,
    request: Request,
) -> StatusCode {
    let inbound = match inbound::admit(
        &relay,
        request,
        RUNTIME_UPDATE_PATH,
        MAX_RUNTIME_UPDATE_BODY,
    )
    .await
    {
        Ok(inbound) => inbound,
        Err(status) => return status,
    };
    let Ok(hint) = serde_json::from_slice::<RuntimeUpdateAdmissionHint>(&inbound.body) else {
        return StatusCode::BAD_REQUEST;
    };
    if !valid_hint(&hint) {
        return StatusCode::BAD_REQUEST;
    }
    if let Err(status) = inbound
        .owns(&relay, sandbox_shard_id(hint.sandbox_id.as_str()))
        .await
    {
        return status;
    }
    if !inbound.wake.runtime_updates.enqueue_local(hint) {
        record_direct("receiver_full");
        return StatusCode::TOO_MANY_REQUESTS;
    }
    record_direct("accepted");
    StatusCode::NO_CONTENT
}

fn record_direct(result: &'static str) {
    metrics::counter!("cma_relay_runtime_update_wake_total", "result" => result).increment(1);
}
