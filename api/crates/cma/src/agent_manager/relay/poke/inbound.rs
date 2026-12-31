//! Admission shared by every signed hint a peer sends this member.
//!
//! A hint is admitted only with a fresh proof signed for this exact path and
//! body, from a live member, for a bucket this member owns now.
use axum::{
    body::{to_bytes, Bytes},
    extract::Request,
    http::StatusCode,
};
use cma_conversation_service::poke_inbound_policy::{poke_bucket, poke_peer, poke_refresh, poke_target, RefreshRefusal};
use layer2_core::{sandbox_shard_id, SandboxId, SHARD_BUCKET_COUNT};
use std::sync::Arc;
use tokio::{
    sync::{Notify, SemaphorePermit},
    time::{timeout, Instant},
};

use super::{recipient, record, Routed, WakeAfterCommit, NETWORK_BUDGET};
use crate::agent_manager::relay::{authentication::Proof, Relay, WorkKind, PROOF};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum PokeKind {
    Lane(WorkKind),
    Command,
}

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
    if !poke_target(path, parts.uri.path_and_query().map(|uri| uri.as_str()))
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
        record("invalid_proof");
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
    pub(super) async fn owns(&self, relay: &Relay, bucket: u16) -> Result<(), StatusCode> {
        if !poke_bucket(bucket, SHARD_BUCKET_COUNT) {
            return Err(StatusCode::BAD_REQUEST);
        }
        if !poke_peer(&self.wake.local, &self.proof.sender, &self.proof.owner.instance_id) {
            record("wrong_peer");
            return Err(StatusCode::FORBIDDEN);
        }
        // New peers may send before our next heartbeat. Subscribe before reading
        // to cover publication racing the check. One coalesced refresh suffices
        // for the whole burst, without replaying a proof or granting authority.
        let mut revisions = self.wake.routing.subscribe_placement_revision();
        let current = || self.wake.routing.snapshot(Instant::now());
        let confirmed = || current().filter(|view| view.contains_member(&self.proof.sender));
        let view = if let Some(view) = confirmed() {
            view
        } else {
            relay.coordinator.request_membership_refresh();
            // A delayed revision can already be superseded by another join or
            // drain. Wait for matching membership and placement in one budget.
            let wait = async {
                while revisions.changed().await.is_ok() && relay.coordinator.is_ready() {
                    if let Some(view) = confirmed() {
                        return Some(view);
                    }
                }
                None
            };
            let result = timeout(NETWORK_BUDGET / 2, wait).await;
            let ready = relay.coordinator.is_ready()
                && self.wake.peer.as_ref().is_some_and(|p| !p.inbound.is_closed());
            let refreshed = result.ok().flatten();
            let current = ready && refreshed.is_none() && current().is_some();
            match poke_refresh(ready, refreshed, current) {
                Ok(view) => view,
                Err(RefreshRefusal::Unavailable) => return Err(StatusCode::SERVICE_UNAVAILABLE),
                Err(RefreshRefusal::Unconfirmed) => {
                    record("unconfirmed_sender");
                    return Err(StatusCode::FORBIDDEN);
                }
            }
        };
        if !self.proof.is_current() {
            record("expired_proof");
            return Err(StatusCode::FORBIDDEN);
        }
        let Some(owner) = view
            .owner_of(bucket)
            .filter(|owner| owner.instance_id == self.wake.local)
        else {
            return Err(StatusCode::CONFLICT);
        };
        if self.proof.owner != recipient(owner) {
            record("wrong_recipient");
            return Err(StatusCode::FORBIDDEN);
        }
        Ok(())
    }

    pub(super) fn notify_lanes(&self) {
        for kind in WorkKind::ALL {
            self.wake.lanes[kind as usize].notify_one();
        }
        if let Some(wake) = self.wake.command_admitted.get() {
            wake.notify_one();
        }
    }
}

impl WakeAfterCommit {
    pub(crate) fn attach_command_admitted(&self, wake: Arc<Notify>) {
        let _ = self.command_admitted.set(wake);
    }

    /// Wake the command scheduler on the current owner of `sandbox`'s shard so
    /// commands admitted on a non-owner replica do not wait out idle discovery.
    pub(crate) fn command_committed(&self, sandbox: &SandboxId) {
        let bucket = sandbox_shard_id(sandbox.as_str());
        match self.resolve(bucket) {
            Routed::Local => {
                if let Some(wake) = self.command_admitted.get() {
                    wake.notify_one();
                }
                record("local");
            }
            Routed::Peer(target) => {
                if let Some(peer) = &self.peer {
                    peer.enqueue(self.clone(), target, bucket, PokeKind::Command);
                }
            }
            Routed::NoCurrentView => {
                if let Some(wake) = self.command_admitted.get() {
                    wake.notify_one();
                }
                record("no_current_view");
            }
            Routed::NoOwner => {
                if let Some(wake) = self.command_admitted.get() {
                    wake.notify_one();
                }
                record("no_owner");
            }
            Routed::Unrouted => {
                if let Some(wake) = self.command_admitted.get() {
                    wake.notify_one();
                }
            }
        }
    }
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
            .acquire_many(super::MAX_CONCURRENT as u32)
            .await
            .unwrap()
    }

    pub(in crate::agent_manager::relay) fn fixture_poke_state(
        &self,
        target: &str,
        bucket: u16,
    ) -> (bool, Option<Instant>) {
        let queue = self.peer.as_ref().unwrap().queue.lock().unwrap();
        let pending = queue
            .pending
            .iter()
            .any(|(peer, shard, _)| peer == target && *shard == bucket);
        let recent = queue
            .recent
            .iter()
            .filter(|((peer, shard, _), _)| peer == target && *shard == bucket)
            .map(|(_, until)| *until)
            .max();
        (pending, recent)
    }
}
