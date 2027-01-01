//! Publish lifecycle routing from one confirmed membership generation.

use crate::agent_ownership::{MembershipUpdate, OwnershipCoordinator, OwnershipError, remaining_ns};
use crate::routing::lifecycle_wake_generation;
use cma_sandbox_domain::ownership::Member;
use std::sync::Arc;
use tokio::{sync::{Notify, watch}, time::{Instant, sleep_until}};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("shard_lifecycle_spec.rs");

/// Membership and the published view must carry the same routing generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_generations_match_result(member_generation, view_generation, result)))]
pub fn lifecycle_generations_match(member_generation: u64, view_generation: u64) -> bool {
    member_generation == view_generation
}

/// The lifecycle scope remains live only while both sampled windows are positive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_scope_windows_result(member_span_ns, view_span_ns, result)))]
pub fn lifecycle_scope_windows(member_span_ns: i128, view_span_ns: i128) -> bool {
    member_span_ns > 0 && view_span_ns > 0
}

/// Accept a sample at or after its start and strictly before its expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_sample_window_result(start_span_ns, expiry_span_ns, result)))]
pub fn shard_sample_window(start_span_ns: i128, expiry_span_ns: i128) -> bool {
    start_span_ns <= 0 && expiry_span_ns > 0
}

/// Advance a revision exactly once for a changed view, preserving overflow evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_revision_advance_result(previous, revised, result)))]
pub fn shard_revision_advance(previous: u64, revised: bool) -> Option<u64> {
    previous.checked_add(if revised { 1 } else { 0 })
}

/// Publish the exact resulting revision when the locked state changed it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_revision_notice_result(before, after, result)))]
pub fn shard_revision_notice(before: u64, after: u64) -> Option<u64> {
    if before == after {
        None
    } else {
        Some(after)
    }
}

/// Standalone routing accepts exactly its own confirmed member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures standalone_membership_result(standalone, local, members@, result)))]
pub fn standalone_membership(standalone: bool, local: &str, members: &[&Member]) -> bool {
    !standalone || matches!(members, [member] if member.instance_id.as_str() == local)
}

/// Return the first rank occupied by the exact local member.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_member_rank_result(local, members@, result)))]
pub fn shard_member_rank(local: &str, members: &[Member]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= members.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] members@[i]).instance_id@ != local@,
        decreases members.len() - index,
    ))]
    while index < members.len() {
        if members[index].instance_id.as_str() == local {
            return Some(index);
        }
        index += 1;
    }
    None
}

/// Milliseconds from the membership sample to the member's stored expiry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_member_offset_result(sample_ms, expiry_ms, result)))]
pub fn shard_member_offset(sample_ms: i64, expiry_ms: i64) -> u64 {
    let elapsed = expiry_ms as i128 - sample_ms as i128;
    let capped = if elapsed < i64::MIN as i128 {
        i64::MIN as i128
    } else if elapsed > i64::MAX as i128 {
        i64::MAX as i128
    } else {
        elapsed
    };
    if capped < 0 {
        (capped + (u64::MAX as i128 + 1)) as u64
    } else {
        capped as u64
    }
}

/// Whether publication requires comparing buckets before waking local lanes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ShardLanePlan {
    Quiet,
    CompareAssignments,
    Wake,
}

/// A skipped generation can hide the loss and regain of the same buckets.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_lane_plan_result(revised, assigned, previous, current, result)))]
pub fn shard_lane_plan(revised: bool, assigned: usize, previous: u64, current: u64) -> ShardLanePlan {
    if !revised || assigned == 0 {
        ShardLanePlan::Quiet
    } else if current > previous && current - previous > 1 {
        ShardLanePlan::Wake
    } else {
        ShardLanePlan::CompareAssignments
    }
}

/// The assignment builder supplies both lists in ascending bucket order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        forall |left: int, right: int| 0 <= left < right < previous.len() ==>
            #[trigger] previous@[left] < #[trigger] previous@[right],
        forall |left: int, right: int| 0 <= left < right < current.len() ==>
            #[trigger] current@[left] < #[trigger] current@[right],
    ensures shard_gained_bucket_result(previous@, current@, result),
))]
pub fn shard_gained_bucket(previous: &[u16], current: &[u16]) -> bool {
    let mut old = 0;
    let mut new = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            old <= previous.len(), new <= current.len(),
            forall |left: int, right: int| 0 <= left < right < previous.len() ==>
                #[trigger] previous@[left] < #[trigger] previous@[right],
            forall |left: int, right: int| 0 <= left < right < current.len() ==>
                #[trigger] current@[left] < #[trigger] current@[right],
            forall |index: int| 0 <= index < new ==> previous@.contains(#[trigger] current@[index]),
            forall |index: int| 0 <= index < old && new < current.len() ==>
                (#[trigger] previous@[index]) < current@[new as int],
        decreases (current.len() - new) + (previous.len() - old),
    ))]
    while new < current.len() {
        let bucket = current[new];
        if old == previous.len() || previous[old] > bucket {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert forall |index: int| 0 <= index < previous.len()
                    implies (#[trigger] previous@[index]) != bucket by {
                    if old < index {
                        assert(previous@[old as int] < previous@[index]);
                    }
                }
                assert(!previous@.contains(current@[new as int]));
            }
            return true;
        }
        if previous[old] == bucket {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(previous@.contains(current@[new as int]));
            }
            new += 1;
        }
        old += 1;
    }
    false
}

/// One iteration of the Lamping–Veach Jump Consistent Hash recurrence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_jump_step_result(key, previous, result)))]
pub fn shard_jump_step(key: u64, previous: u64) -> (u64, u64) {
    let modulus = u64::MAX as u128 + 1;
    let mixed = ((key as u128 * 2_862_933_555_777_941_757 + 1) % modulus) as u64;
    let scaled_rank = (((previous as u128 + 1) * 2_147_483_648) % modulus) as u64;
    let divisor = mixed / 8_589_934_592 + 1;
    (mixed, scaled_rank / divisor)
}

/// Return the exact member addressed by a published bucket assignment.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures shard_bucket_owner_result(assignments, members@, bucket, result)))]
pub fn shard_bucket_owner<'a>(
    assignments: Option<&[usize]>, members: &'a [Member], bucket: u16,
) -> Option<&'a Member> {
    let assignments = assignments?;
    let bucket = bucket as usize;
    if bucket >= assignments.len() {
        return None;
    }
    let rank = assignments[bucket];
    if rank < members.len() {
        Some(&members[rank])
    } else {
        None
    }
}

/// Only a revised placement with a lane request needs a readiness sample.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_lane_wake_result(revised, requested, result)))]
pub fn lifecycle_lane_wake(revised: bool, requested: bool) -> bool {
    revised && requested
}

/// The result of applying a membership sample to the router.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct PlacementChange {
    pub revised: bool,
    pub wake_local_lanes: bool,
}

/// Router publication receives the original membership and clock sample.
pub trait ShardLifecyclePort: Sync {
    type View: Send;
    fn replace_membership(
        &self,
        update: &MembershipUpdate,
        now: Instant,
    ) -> Result<PlacementChange, OwnershipError>;
    fn snapshot(&self, now: Instant) -> Option<Self::View>;
    fn report_revision(&self, current: Option<&Self::View>, now: Instant);
    fn assigned(&self, current: &Self::View) -> bool;
    fn generation(&self, current: &Self::View) -> u64;
    fn valid_until(&self, current: &Self::View) -> Instant;
    fn drain(&self);
}

// formal: core — Apply each watch value and its independent lane and lifecycle generation plans, then wait for the next observation. | Tokio Notify and watch | Readiness is read only for a placement that wakes lanes; a no is passed forward and the rule decides from every part. Also decided by shard_lifecycle::local_lanes_wake. | routing::lifecycle_wake_generation
pub async fn run_membership_updates<Port: ShardLifecyclePort>(
    port: &Port,
    coordinator: &OwnershipCoordinator,
    lanes: &[Arc<Notify>],
    lifecycle: Option<&Notify>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut updates = coordinator.subscribe_membership();
    let mut lifecycle_generation = None;
    loop {
        if *shutdown.borrow() {
            break;
        }
        let update = {
            let latest = updates.borrow_and_update();
            (*latest).clone()
        };
        let now = Instant::now();
        let change = port.replace_membership(&update, now);
        let current = port.snapshot(now);
        match change {
            Ok(change) => {
                if change.revised {
                    port.report_revision(current.as_ref(), now);
                }
                let serving = lifecycle_lane_wake(change.revised, change.wake_local_lanes)
                    && coordinator.is_ready();
                if local_lanes_wake(change.revised, change.wake_local_lanes, serving) {
                    for lane in lanes {
                        lane.notify_one();
                    }
                }
            }
            Err(error) => tracing::warn!(%error, "shard membership publication refused"),
        }

        // Qualification may publish before this consumer. Lifecycle has its own cursor.
        if let (Some(wake), Some(view)) = (lifecycle, &current) {
            if let Some(generation) = lifecycle_wake_generation(
                coordinator.is_ready(),
                port.assigned(view),
                lifecycle_generation,
                port.generation(view),
            ) {
                lifecycle_generation = Some(generation);
                wake.notify_one();
            }
        }

        let deadline = match update {
            MembershipUpdate::Confirmed(sample) => Some(sample.valid_until),
            MembershipUpdate::Unavailable { .. } => None,
        };
        let deadline = current.map(|view| port.valid_until(&view)).or(deadline);
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            changed = updates.changed() => {
                if changed.is_err() {
                    break;
                }
            }
            () = wait_for_expiry(deadline) => {
                metrics::counter!("cma_shard_membership_refresh_total", "outcome" => "requested_on_expiry").increment(1);
                coordinator.expire_membership_view();
                coordinator.request_membership_refresh();
            }
        }
    }
    port.drain();
}

// formal: blocked — Await the supplied deadline or leave an absent timer pending. | shard_lifecycle::tests::lifecycle_and_lane_wakes_keep_distinct_observations
async fn wait_for_expiry(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

// formal: core — Express the original clock sample as two signed live spans beside the two generations. | shard_lifecycle::lifecycle_scope_holds
pub fn lifecycle_scope_is_live(
    (member_generation, member_until): (u64, Instant),
    (view_generation, view_until): (u64, Instant),
    now: Instant,
) -> bool {
    let member_ns = remaining_ns(member_until, now);
    let view_ns = remaining_ns(view_until, now);
    lifecycle_scope_holds(member_generation, view_generation, member_ns, view_ns)
}

/// Rule — The local lanes wake only for a revised placement that asked for it, and only while the member serves.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures local_lanes_wake_result(revised, requested, serving, holds)))]
pub fn local_lanes_wake(revised: bool, requested: bool, serving: bool) -> bool {
    lifecycle_lane_wake(revised, requested) && serving
}

/// Rule — A lifecycle scope holds only if the member and the view name the same generation and both are still live.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures lifecycle_scope_result(member_generation, view_generation, member_span_ns, view_span_ns, holds)))]
pub fn lifecycle_scope_holds(
    member_generation: u64,
    view_generation: u64,
    member_span_ns: i128,
    view_span_ns: i128,
) -> bool {
    lifecycle_generations_match(member_generation, view_generation)
        && lifecycle_scope_windows(member_span_ns, view_span_ns)
}

#[cfg(test)]
#[path = "shard_lifecycle_tests.rs"]
mod tests;
