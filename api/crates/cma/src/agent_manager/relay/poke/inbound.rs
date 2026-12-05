//! Admission shared by every signed hint a peer sends this member.
//!
//! A hint is admitted only with a fresh proof signed for this exact path and
//! body, from a live member, for a bucket this member owns now.
use axum::{
    body::{to_bytes, Bytes},
    extract::Request,
    http::StatusCode,
};
use layer2_core::{
    agent_ownership::{MembershipUpdate, PROTOCOL_VERSION},
    SHARD_BUCKET_COUNT,
};
use tokio::{
    sync::SemaphorePermit,
    time::{timeout, Instant},
};

use super::{recipient, record, WakeAfterCommit, NETWORK_BUDGET};
use crate::agent_manager::relay::{authentication::Proof, Relay, PROOF};

/// A peer request whose proof verified, holding its inbound permit.
pub(super) struct Inbound<'a> {
    pub(super) wake: &'a WakeAfterCommit,
    pub(super) proof: Proof,
    pub(super) body: Bytes,
    _permit: SemaphorePermit<'a>,
}

/// Verify a peer's signed request to `path`, reading at most `max_body` bytes.
pub(super) async fn admit<'a>(
    relay: &'a Relay,
    request: Request,
    path: &str,
    max_body: usize,
) -> Result<Inbound<'a>, StatusCode> {
    let Some(wake) = relay.poke_wake.get() else {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Some(peer) = &wake.peer else {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    };
    if !relay.coordinator.is_ready() || peer.inbound.is_closed() {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let Ok(permit) = peer.inbound.try_acquire() else {
        record("receiver_full");
        return Err(StatusCode::TOO_MANY_REQUESTS);
    };
    let (parts, body) = request.into_parts();
    if parts
        .uri
        .path_and_query()
        .is_none_or(|uri| uri.as_str() != path)
        || parts.headers.get_all(PROOF).iter().count() != 1
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let Some(proof) = parts
        .headers
        .get(PROOF)
        .and_then(|value| value.to_str().ok())
    else {
        return Err(StatusCode::FORBIDDEN);
    };
    let Ok(Ok(body)) = timeout(NETWORK_BUDGET, to_bytes(body, max_body)).await else {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    };
    let Ok(proof) =
        peer.authentication
            .verify(proof, &parts.method, &parts.uri, &parts.headers, &body)
    else {
        return Err(StatusCode::FORBIDDEN);
    };
    Ok(Inbound {
        wake,
        proof,
        body,
        _permit: permit,
    })
}

impl Inbound<'_> {
    /// Admit the hint for `bucket`: the sender is a live member and this
    /// member is the bucket's current owner, as the proof names it.
    pub(super) fn owns(&self, relay: &Relay, bucket: u16) -> Result<(), StatusCode> {
        if bucket >= SHARD_BUCKET_COUNT {
            return Err(StatusCode::BAD_REQUEST);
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
                    member.instance_id == self.proof.sender
                        && member.instance_id != self.wake.local
                        && !member.draining
                        && member.protocol == PROTOCOL_VERSION
                        && member.is_live(membership_now)
                })
            }
            _ => false,
        };
        if !sender_is_live {
            // The cluster HMAC already verified this peer. Prompt an immediate
            // membership refresh so a newly restarted incarnation is discovered
            // without waiting out the heartbeat interval.
            relay.coordinator.request_membership_refresh();
            return Err(StatusCode::FORBIDDEN);
        }
        let Some(view) = self.wake.routing.snapshot(now) else {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        };
        let Some(owner) = view
            .owner_of(bucket)
            .filter(|owner| owner.instance_id == self.wake.local)
        else {
            return Err(StatusCode::CONFLICT);
        };
        if self.proof.owner != recipient(owner) {
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }
}
