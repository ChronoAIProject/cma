//! Admission for dedicated interrupt pickup and the shared command queue.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("scheduler_pickup_spec.rs");

// Rule — Use ordinary room first, then admit controls only below half the configured concurrency.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures control_capacity_rule(active, concurrency, active_interrupts, allowed)))]
pub fn control_capacity(
    active: usize,
    concurrency: usize,
    active_interrupts: Option<usize>,
) -> bool {
    active < concurrency || matches!(active_interrupts, Some(count) if count < concurrency / 2)
}

// Rule — A dedicated read needs control capacity, no queued interrupt and no outstanding pickup read.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures control_poll_rule(has_capacity, queued_interrupt, pending_read, allowed)))]
pub fn control_poll_allowed(
    has_capacity: bool,
    queued_interrupt: bool,
    pending_read: bool,
) -> bool {
    has_capacity && !queued_interrupt && !pending_read
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PickupOwnerScope<T> {
    Unscoped,
    Current(Vec<T>),
    Unavailable,
}

// Rule — Standalone pickup reads without an owner scope, while coordinated pickup requires a nonempty current scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pickup_owner_scope_rule(&observed, &result)))]
pub fn pickup_owner_scope<T>(observed: Option<Result<Vec<T>, ()>>) -> PickupOwnerScope<T> {
    match observed {
        None => PickupOwnerScope::Unscoped,
        Some(Ok(ids)) if !ids.is_empty() => PickupOwnerScope::Current(ids),
        Some(_) => PickupOwnerScope::Unavailable,
    }
}

// Rule — Only IDs absent from both the original queue and the active set can enter the queue.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures queue_id_available_rule(queued, active, allowed)))]
pub fn queue_id_available(queued: bool, active: bool) -> bool {
    !(queued || active)
}

// Rule — A recorded backoff postpones admission only while a positive duration remains.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures queue_backoff_pending_rule(remaining_ns, wait)))]
pub fn queue_backoff_pending(remaining_ns: Option<u128>) -> bool {
    matches!(remaining_ns, Some(nanos) if nanos > 0)
}

// Rule — Only dispatched commands with a reconciliation hint consult the pacing cache before enqueue.
#[cfg_attr(verus_keep_ghost, verus_spec(lookup => ensures queue_reconcile_lookup_rule(dispatched, reconcile_current, streaming_progress, lookup)))]
pub fn queue_reconcile_lookup(
    dispatched: bool,
    reconcile_current: bool,
    streaming_progress: bool,
) -> bool {
    dispatched && (reconcile_current || streaming_progress)
}

use crate::agent_schedule_rules::{agent_dedicated_pickup, agent_queue_index, AgentQueueLane};
use crate::ReconcileSchedule;
use layer2_core::{
    agent_ownership::OwnershipCoordinator, ids::AgentCommandId,
    sandbox::agent_io::ScheduledAgentCommand, AgentId,
};
use std::collections::{BTreeSet, HashMap, VecDeque};
use tokio::time::Instant;

// formal: core — Look for an interrupt anywhere in the original FIFO. | agent_schedule_rules::agent_queue_index
pub(crate) fn has_queued_interrupt(queued: &VecDeque<ScheduledAgentCommand>) -> bool {
    let classes: Vec<_> = queued.iter().map(|command| command.interrupt).collect();
    agent_queue_index(AgentQueueLane::InterruptOnly, &classes).is_some()
}

/// Check the dedicated discovery lane while keeping the pending-read observation lazy.
// formal: core — Read the complete queue only with capacity, and check the outstanding task only when no interrupt is queued. | agent_schedule_rules::agent_dedicated_pickup
pub fn can_poll_controls(
    has_capacity: bool,
    queued: &VecDeque<ScheduledAgentCommand>,
    read_pending: impl FnOnce() -> bool,
) -> bool {
    agent_dedicated_pickup(has_capacity, || has_queued_interrupt(queued), read_pending)
}

/// Read current owner IDs before dispatching the optional scoped pickup query.
// formal: core — Observe the original coordinator and retain the exact current owner list or refuse empty scope. | scheduler_pickup::pickup_owner_scope
pub async fn pickup_owners(ownership: Option<&OwnershipCoordinator>) -> PickupOwnerScope<String> {
    let observed = match ownership {
        Some(owner) if owner.is_ready() => Some(Ok(owner
            .owned()
            .await
            .into_iter()
            .filter(|authority| authority.is_current())
            .map(|authority| authority.token.agent_id.to_string())
            .collect())),
        Some(_) => Some(Err(())),
        None => None,
    };
    pickup_owner_scope(observed)
}

/// Add admitted discoveries in their original page order.
// formal: core — Apply identity, backoff and pacing decisions before retaining a discovered command. | scheduler_pickup::queue_reconcile_lookup
pub fn enqueue(
    queued: &mut VecDeque<ScheduledAgentCommand>,
    items: Vec<ScheduledAgentCommand>,
    in_flight: &BTreeSet<AgentCommandId>,
    not_before: &HashMap<AgentCommandId, (Instant, Option<AgentId>)>,
    reconciliation: &ReconcileSchedule,
    mut skipped_current: impl FnMut(),
) {
    let already_queued: BTreeSet<_> = queued.iter().map(|item| item.id.clone()).collect();
    for item in items {
        let queued_before_page = already_queued.contains(&item.id);
        let active = !queued_before_page && in_flight.contains(&item.id);
        if !queue_id_available(queued_before_page, active) {
            continue;
        }
        let remaining_ns = not_before
            .get(&item.id)
            .and_then(|(until, _)| until.checked_duration_since(Instant::now()))
            .map(|remaining| remaining.as_nanos());
        if queue_backoff_pending(remaining_ns) {
            continue;
        }
        if queue_reconcile_lookup(
            item.dispatched,
            item.reconcile_current,
            item.streaming_progress,
        ) && reconciliation.current(&item.id, Instant::now(), item.streaming_progress)
        {
            skipped_current();
            continue;
        }
        queued.push_back(item);
    }
}
