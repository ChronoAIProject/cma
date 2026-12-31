//! A committed prepared consumption relayed to its lane owner as itself.
//!
//! The receipt names the consumption, its wake and the process that observed
//! the commit. The owner admits it like a bucket Poke and acknowledges it with
//! 204 only once its own hand-off holds it; a full hand-off answers 429. Until
//! an owner accepts it, the sender keeps the exact receipt and offers it again
//! on later passes: at most eight times per window, then again after a
//! cooldown. Neither an older owner without this route (404) nor exhausted
//! attempts turn the receipt into a bucket Poke, which carries no receipt. A
//! receipt is abandoned, with its identity logged, only when the hand-off that
//! would keep it is full.
use std::sync::Arc;
use std::time::Duration;

use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, Uri},
};
use cma_conversation_service::prepared_wake_policy::{
    prepared_attempt, prepared_receipt_field, prepared_reply, prepared_window_full, PreparedAttempt,
    PreparedReply,
};
use cma_conversation_service::scheduler_pickup::queue_backoff_pending;
use layer2_core::warm_pool::WarmPoolLane;
use tokio::time::Instant;

use super::prepared_wake::record_prepared;
use super::{inbound, recipient, Peer, WakeAfterCommit};
use crate::{
    agent_manager::relay::Relay,
    store::native_prepared::{PreparedCommit, PreparedConsumption, PreparedWake, WakeOrigin},
    telemetry::evidence::process,
};

pub(in crate::agent_manager::relay) const PREPARED_PATH: &str = "/internal/relay/v1/prepared";
const MAX_RECEIPT_BODY: usize = 4096;
/// Relay attempts per window; an unaccepted receipt then waits out the cooldown.
#[cfg(test)]
pub(in crate::agent_manager::relay) use cma_conversation_service::prepared_wake_policy::MAX_RELAY_ATTEMPTS;
const RELAY_RETRY_COOLDOWN: Duration = Duration::from_secs(30);

/// The wire form of one committed consumption receipt.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::agent_manager::relay) struct PreparedReceipt {
    pub(in crate::agent_manager::relay) operation_id: String,
    pub(in crate::agent_manager::relay) reservation_id: String,
    pub(in crate::agent_manager::relay) sandbox_id: String,
    pub(in crate::agent_manager::relay) lane: WarmPoolLane,
    pub(in crate::agent_manager::relay) commit: PreparedCommit,
    pub(in crate::agent_manager::relay) wake_id: String,
    pub(in crate::agent_manager::relay) origin_pod: String,
    pub(in crate::agent_manager::relay) origin_pod_uid: String,
    pub(in crate::agent_manager::relay) origin_incarnation: String,
    pub(in crate::agent_manager::relay) committed_at_ms: i64,
}

impl PreparedReceipt {
    fn new(wake: &PreparedWake) -> Self {
        let consumption = &wake.consumption;
        Self {
            operation_id: consumption.operation_id.clone(),
            reservation_id: consumption.reservation_id.clone(),
            sandbox_id: consumption.sandbox_id.clone(),
            lane: consumption.lane,
            commit: consumption.commit,
            wake_id: wake.wake_id.clone(),
            origin_pod: wake.origin.pod.clone(),
            origin_pod_uid: wake.origin.pod_uid.clone(),
            origin_incarnation: wake.origin.incarnation.clone(),
            committed_at_ms: wake.origin.committed_at_ms,
        }
    }

    /// The receipt as relayed here by `sender`, if every field is bounded.
    fn into_wake(self, sender: &str) -> Option<PreparedWake> {
        let required = [
            &self.operation_id,
            &self.reservation_id,
            &self.sandbox_id,
            &self.wake_id,
            &self.origin_pod,
            &self.origin_incarnation,
        ];
        if !required
            .iter()
            .all(|field| prepared_receipt_field(field, true))
            || !prepared_receipt_field(&self.origin_pod_uid, false)
        {
            return None;
        }
        Some(PreparedWake {
            consumption: PreparedConsumption {
                operation_id: self.operation_id,
                reservation_id: self.reservation_id,
                sandbox_id: self.sandbox_id,
                lane: self.lane,
                commit: self.commit,
            },
            wake_id: self.wake_id,
            origin: WakeOrigin {
                pod: self.origin_pod,
                pod_uid: self.origin_pod_uid,
                incarnation: self.origin_incarnation,
                committed_at_ms: self.committed_at_ms,
                committed_mono_ns: None,
                relayed_by: Some(sender.to_owned()),
            },
            relay_attempts: 0,
            relay_retry_at: None,
        })
    }
}

/// A receipt in flight to a peer. Unless an owner accepted it, dropping it
/// hands the receipt back to this member, where a later pass routes it again.
/// The window's last unaccepted attempt starts the cooldown as it returns.
struct Forward {
    home: WakeAfterCommit,
    wake: Option<PreparedWake>,
}

impl Drop for Forward {
    fn drop(&mut self) {
        if let Some(mut wake) = self.wake.take() {
            if prepared_window_full(wake.relay_attempts) && wake.relay_retry_at.is_none() {
                wake.relay_retry_at = Some(Instant::now() + RELAY_RETRY_COOLDOWN);
            }
            self.home.hold(wake, false, "sender_handoff_full");
        }
    }
}

impl WakeAfterCommit {
    /// Send `wake` to the peer that owns its lane. `reason` says why it moves.
    pub(super) fn forward_prepared(
        &self,
        target: String,
        mut wake: PreparedWake,
        reason: &'static str,
    ) {
        let Some(peer) = self.peer.clone() else {
            self.hold(wake, false, "handoff_full");
            return;
        };
        let cooling = prepared_window_full(wake.relay_attempts)
            && wake.relay_retry_at.is_some_and(|retry_at| {
                queue_backoff_pending(retry_at.checked_duration_since(Instant::now()).map(|time| time.as_nanos()))
            });
        match prepared_attempt(wake.relay_attempts, cooling) {
            PreparedAttempt::Wait => {
                record_prepared("cooling_down");
                self.hold(wake, false, "handoff_full");
                return;
            }
            PreparedAttempt::Send { attempt, reset_cooldown } => {
                if reset_cooldown {
                    wake.relay_retry_at = None;
                }
                wake.relay_attempts = attempt;
            }
        }
        let mut forward = Forward {
            home: self.clone(),
            wake: Some(wake),
        };
        let task_peer = peer.clone();
        if !peer.tasks.spawn(async move {
            let result = task_peer.deliver_prepared(&mut forward, &target).await;
            if let Some(wake) = &forward.wake {
                log_forwarded(wake, reason, &target, result);
            }
            record_prepared(result);
        }) {
            record_prepared("queue_closed");
        }
    }
}

impl Peer {
    /// Deliver the receipt to the lane's current owner. Only a receipt the
    /// owner accepted, or one this member's own worker now holds, leaves
    /// `forward` empty; any other outcome keeps it for redelivery.
    async fn deliver_prepared(&self, forward: &mut Forward, target: &str) -> &'static str {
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
        let Some(wake) = forward.wake.as_ref() else {
            return "empty";
        };
        let home = &forward.home;
        let bucket = wake.consumption.lane.shard_id();
        let Some(view) = home.routing.snapshot(Instant::now()) else {
            return "no_current_view";
        };
        let Some(owner) = view.owner_of(bucket) else {
            return "no_owner";
        };
        if owner.instance_id == home.local {
            // Ownership moved here meanwhile: this member's worker takes it.
            if let Some(wake) = forward.wake.take() {
                log_forwarded(&wake, "owner_changed", target, "owner_is_local");
                home.hold(wake, true, "handoff_full");
            }
            return "owner_is_local";
        }
        let body = serde_json::to_vec(&PreparedReceipt::new(wake)).expect("serialize receipt");
        let uri = Uri::from_static(PREPARED_PATH);
        let Ok(headers) = self.authentication.signed_headers(
            &home.local,
            &recipient(owner),
            &Method::POST,
            &uri,
            HeaderMap::new(),
            &body,
        ) else {
            return "signing_failed";
        };
        let result = self
            .client
            .post(format!(
                "{}{PREPARED_PATH}",
                owner.relay_address.trim_end_matches('/')
            ))
            .headers(headers)
            .body(body)
            .send()
            .await;
        match &result {
            Ok(response) => match prepared_reply(response.status().as_u16()) {
                PreparedReply::Accepted => {
                    if let Some(wake) = forward.wake.take() {
                        log_forwarded(&wake, "delivery", &owner.instance_id, "delivered");
                    }
                    "delivered"
                }
                PreparedReply::Backpressure => "peer_backpressure",
                PreparedReply::Unsupported => "owner_unsupported",
                PreparedReply::Refused => "refused",
            },
            Err(error) if error.is_timeout() => "network_timeout",
            Err(_) => "network_error",
        }
    }
}

fn log_forwarded(wake: &PreparedWake, reason: &'static str, target: &str, result: &'static str) {
    let identity = process();
    let consumption = &wake.consumption;
    tracing::info!(
        operation_id = %consumption.operation_id,
        reservation_id = %consumption.reservation_id,
        sandbox_id = %consumption.sandbox_id,
        lane = %consumption.lane.as_str(),
        wake_id = %wake.wake_id,
        reason = %reason,
        target = %target,
        result = %result,
        relay_attempts = wake.relay_attempts,
        origin_incarnation = %wake.origin.incarnation,
        pod = %identity.pod,
        pod_uid = %identity.pod_uid(),
        incarnation = %identity.incarnation,
        "wpv2_prepared_wake_forwarded"
    );
}

/// Admit a relayed receipt for a lane this member owns and hand it to the worker.
pub(in crate::agent_manager::relay) async fn serve_prepared(
    State(relay): State<Arc<Relay>>,
    request: Request,
) -> StatusCode {
    let inbound = match inbound::admit(&relay, request, PREPARED_PATH, MAX_RECEIPT_BODY).await {
        Ok(inbound) => inbound,
        Err(status) => return status,
    };
    let Ok(receipt) = serde_json::from_slice::<PreparedReceipt>(&inbound.body) else {
        return StatusCode::BAD_REQUEST;
    };
    let Some(wake) = receipt.into_wake(&inbound.proof.sender) else {
        return StatusCode::BAD_REQUEST;
    };
    if let Err(status) = inbound.owns(&relay, wake.consumption.lane.shard_id()).await {
        return status;
    }
    // Acknowledge only a receipt this member's hand-off now holds. A full
    // hand-off refuses it with 429, and the sender keeps it for redelivery.
    let sender = &inbound.proof.sender;
    let received = wake.clone();
    match inbound.wake.hand_over(wake, true) {
        Ok(()) => {
            log_forwarded(&received, "received", sender, "accepted");
            record_prepared("received");
            StatusCode::NO_CONTENT
        }
        Err(refused) => {
            log_forwarded(&refused, "received", sender, "handoff_full");
            record_prepared("handoff_full");
            StatusCode::TOO_MANY_REQUESTS
        }
    }
}
