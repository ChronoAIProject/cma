//! Keep receiver effects inside the currently held Sandbox placement.

use std::future::{poll_fn, Future};
use std::task::Poll;
use std::time::Duration;

use cma_operation_runner::{
    receiver::{
        receiver_placement_renewal, receiver_window_live, sandbox_worker_status,
        ReceiverPlacementRenewal,
    },
    routing::running_placement_holds,
};
use layer2_core::agent_ownership::{ScopedCandidate, WorkScope};
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus};
use layer2_core::SandboxId;
use tokio::sync::watch;
use tokio::time::{sleep_until, Instant};

use super::receiver_placement_rules::placement_loss_reason;

pub const RENEWAL_GRANT_MIN_REMAINING: Duration =
    Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000);

// formal: blocked — Sample time for a present placement and preserve its exact expiry. | Tokio Instant | receiver_placement_renewal | receiver_placement::receiver_renewal_checks_both_expiry_edges
pub fn renewal_placement(placement: Option<Instant>) -> ReceiverPlacementRenewal<Instant> {
    receiver_placement_renewal(
        placement.map(|until| {
            (
                until,
                until.saturating_duration_since(Instant::now()).as_nanos(),
            )
        }),
        RENEWAL_GRANT_MIN_REMAINING.as_nanos(),
    )
}

// formal: blocked — The old deadline must be live before reading placement and still live after any refresh. | Tokio Instant and placement refresh future | receiver_window_live, receiver_placement_renewal | receiver_placement::receiver_renewal_checks_both_expiry_edges
pub async fn ensure_renewal_placement(
    previous: Instant,
    placement: impl Fn() -> Option<Instant>,
    refresh: impl Future<Output = bool>,
) -> Option<Instant> {
    if !receiver_window_live(
        previous
            .saturating_duration_since(Instant::now())
            .as_nanos(),
    ) {
        return None;
    }
    match renewal_placement(placement()) {
        ReceiverPlacementRenewal::Missing => None,
        ReceiverPlacementRenewal::Keep(until) => Some(until),
        ReceiverPlacementRenewal::Refresh => {
            refresh.await;
            placement().filter(|_| {
                receiver_window_live(
                    previous
                        .saturating_duration_since(Instant::now())
                        .as_nanos(),
                )
            })
        }
    }
}

// formal: blocked — Renew the supported persisted phase before observing and refreshing placement. | Store renewal, Tokio Instant and placement refresh future | sandbox_worker_status, receiver_placement_renewal | receiver_placement::receiver_grant_refresh_keeps_store_and_placement_order
pub async fn refresh_renewal_grant<Renewal: Future>(
    kind: MajorOpKind,
    renew: impl FnOnce(SandboxStatus) -> Renewal,
    placement: impl FnOnce() -> Option<Instant>,
    refresh: impl Future<Output = bool>,
) {
    if let Some(status) = sandbox_worker_status(kind) {
        let _ = renew(status).await;
    }
    if matches!(
        renewal_placement(placement()),
        ReceiverPlacementRenewal::Refresh
    ) {
        refresh.await;
    }
}

// formal: core — Compare the assigned member with both the recorded and canonical shard. | cma_operation_runner::routing::running_placement_holds
pub fn assigns_shard(
    scope: &WorkScope<'_>,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> bool {
    running_placement_holds(
        scope,
        member,
        candidate.shard_id,
        layer2_core::sandbox_shard_id(candidate.sandbox_id.as_str()),
    )
}

// formal: core — Return the observed deadline only when the lease member still holds the exact shard. | cma_operation_runner::routing::running_placement_holds
pub fn held_deadline(
    scope: Option<WorkScope<'_>>,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
    valid_until: Instant,
) -> Option<Instant> {
    scope.filter(|scope| assigns_shard(scope, candidate, member))?;
    Some(valid_until)
}

// formal: core — Project the exact current scope and canonical shard through the proved diagnostic rule. | receiver_placement_rules::placement_loss_reason
pub fn loss_reason(
    scope: Option<WorkScope<'_>>,
    candidate: &ScopedCandidate<SandboxId>,
    member: &str,
) -> &'static str {
    placement_loss_reason(
        scope
            .as_ref()
            .map(|scope| assigns_shard(scope, candidate, member)),
    )
}

/// Run the effect while the current placement holds and check every revision.
/// None means the placement ended before the effect completed.
// formal: blocked — Race the effect and observed placement revision, keeping the original polling priority. | Tokio watch and select | while_placed | receiver_placement::revision_resamples_placement_and_stops_the_parked_effect
pub async fn while_held<F: Future>(
    revisions: &mut watch::Receiver<u64>,
    placement: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let placed = while_placed(&placement, effect);
    tokio::pin!(placed);
    loop {
        tokio::select! {
            biased;
            output = &mut placed => return output,
            changed = revisions.changed() => {
                if changed.is_err() || placement().is_none() {
                    return None;
                }
            }
        }
    }
}

// formal: blocked — Read the current deadline and clock before polling the original effect. | Tokio Instant, Sleep and Future polling | receiver_window_live | receiver_placement::exact_expiry_refuses_before_the_effect_is_polled
pub async fn while_placed<F: Future>(
    placement_deadline: impl Fn() -> Option<Instant>,
    effect: F,
) -> Option<F::Output> {
    let mut effect = std::pin::pin!(effect);
    let mut expiry = std::pin::pin!(sleep_until(Instant::now()));
    poll_fn(|cx| loop {
        let Some(deadline) = placement_deadline().filter(|until| {
            receiver_window_live(until.saturating_duration_since(Instant::now()).as_nanos())
        }) else {
            return Poll::Ready(None);
        };
        if expiry.deadline() != deadline {
            expiry.as_mut().reset(deadline);
        }
        if expiry.as_mut().poll(cx).is_pending() {
            return effect.as_mut().poll(cx).map(Some);
        }
    })
    .await
}
