//! Polling an effect while its placement holds, and the one exception.

use std::future::{poll_fn, Future};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::Poll;

use layer2_core::agent_ownership::ScopedCandidate;
use tokio::time::{sleep_until, Instant};

use super::{ReceiverScope, RECEIVER_SCOPE};
use crate::agent_manager::shard_router::ShardView;

/// Held by an effect across a step whose result nobody can obtain again once
/// the step is abandoned midway. While it is held, a placement revision change
/// through which this member provably kept the Sandbox's shard does not drop
/// the effect; the poll that releases the shield is then the effect's last.
/// Losing the shard, also briefly, drops the effect at once, shielded or not.
pub(in crate::sandbox::worker) struct DispatchShield(Arc<AtomicUsize>);

impl Drop for DispatchShield {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// `None` outside a dispatch: no placement can drop the caller there.
pub(in crate::sandbox::worker) fn shield_dispatch() -> Option<DispatchShield> {
    RECEIVER_SCOPE
        .try_with(|scope| {
            scope.shielded.fetch_add(1, Ordering::AcqRel);
            DispatchShield(scope.shielded.clone())
        })
        .ok()
}

impl ReceiverScope {
    /// While a shield is held: until when the current view proves that this
    /// member has held the Sandbox's shard without interruption since the
    /// effect's placement revision.
    pub(super) fn shield_deadline(&self) -> Option<Instant> {
        if self.shielded.load(Ordering::Acquire) == 0 {
            return None;
        }
        let view = self.routing.snapshot(Instant::now())?;
        retained_until(&view, &self.claim.lease.owner_member, &self.candidate)
    }
}

/// A shard that was lost and regained, also unobserved, is a new hold: the
/// router dates it from the regaining revision, after the candidate's.
pub(super) fn retained_until<Id>(
    view: &ShardView,
    member: &str,
    candidate: &ScopedCandidate<Id>,
) -> Option<Instant> {
    let scope = view.work_scope()?;
    let held_since = view.held_since(candidate.shard_id)?;
    (scope.member_instance_id == member && held_since <= candidate.placement_revision)
        .then(|| view.valid_until())
}

pub(super) async fn while_placed<F: Future>(
    placement_deadline: impl Fn() -> Option<Instant>,
    shield_deadline: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let mut effect = std::pin::pin!(effect);
    let mut expiry = std::pin::pin!(sleep_until(Instant::now()));
    poll_fn(|cx| loop {
        let placed = placement_deadline().filter(|until| Instant::now() < *until);
        let shield = || shield_deadline().filter(|until| Instant::now() < *until);
        let Some(deadline) = placed.or_else(shield) else {
            return Poll::Ready(None);
        };
        if expiry.deadline() != deadline {
            expiry.as_mut().reset(deadline);
        }
        if expiry.as_mut().poll(cx).is_pending() {
            if placed.is_some() {
                return effect.as_mut().poll(cx).map(Some);
            }
            // Only the shield holds the effect. Its result is no longer used,
            // and it is dropped by the poll that leaves it unshielded.
            if effect.as_mut().poll(cx).is_ready() || shield().is_none() {
                return Poll::Ready(None);
            }
            return Poll::Pending;
        }
    })
    .await
}
