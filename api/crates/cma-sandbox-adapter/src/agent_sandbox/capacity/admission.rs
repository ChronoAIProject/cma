//! Admission decisions used while the capacity authority holds its state lock.

use std::cmp::Ordering;

use cma_runtime_wire::runtime_failure::capacity::{
    RuntimeCapacityKind, RuntimeWorkloadClass,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

/// Only ordinary requests are subject to the configured reserve.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    reserve_allows_attempt_rule(class, available, reserve, result),
))]
pub fn reserve_allows_attempt(class: RuntimeWorkloadClass, available: usize, reserve: usize) -> bool {
    !matches!(class, RuntimeWorkloadClass::Ordinary) || available > reserve
}

/// Only ordinary requests defer to pending request work.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    immediate_capacity_attempt_rule(kind, class, queued, priority, result),
))]
pub fn immediate_capacity_attempt(
    kind: RuntimeCapacityKind,
    class: RuntimeWorkloadClass,
    queued: usize,
    priority: usize,
) -> bool {
    !matches!(kind, RuntimeCapacityKind::Request)
        || !matches!(class, RuntimeWorkloadClass::Ordinary)
        || (queued == 0 && priority == 0)
}

/// The current head has the only ordinary claim while no priority waiter exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    queued_capacity_attempt_rule(head, ticket, priority, result),
))]
pub fn queued_capacity_attempt(head: Option<u64>, ticket: u64, priority: usize) -> bool {
    priority == 0 && head == Some(ticket)
}

/// The ordinary queue refuses at its configured bound, including a zero bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    queue_has_room_rule(depth, limit, result),
))]
pub fn queue_has_room(depth: usize, limit: usize) -> bool {
    depth < limit
}

/// The open path checks readiness without taking a session or request permit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    open_capacity_ready_rule(class, available, reserve, queued, priority, result),
))]
pub fn open_capacity_ready(
    class: RuntimeWorkloadClass,
    available: usize,
    reserve: usize,
    queued: usize,
    priority: usize,
) -> bool {
    if matches!(class, RuntimeWorkloadClass::Ordinary) {
        queued == 0 && priority == 0 && available > reserve
    } else {
        available > 0
    }
}

/// An observed deadline admits attempts only strictly before it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    capacity_deadline_elapsed_rule(observed, result),
))]
pub fn capacity_deadline_elapsed(observed: Ordering) -> bool {
    !matches!(observed, Ordering::Less)
}

/// The sequence uses the original wrapping ticket arithmetic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    next_capacity_ticket_rule(previous, result),
))]
pub fn next_capacity_ticket(previous: u64) -> u64 {
    if previous == u64::MAX {
        0
    } else {
        previous + 1
    }
}

/// Cancellation removes the given ticket and preserves every other entry.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    capacity_ticket_remains_rule(observed, cancelled, result),
))]
pub fn capacity_ticket_remains(observed: u64, cancelled: u64) -> bool {
    observed != cancelled
}

/// Dropping a registered priority waiter decrements its count without underflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    remaining_capacity_waiters_rule(previous, result),
))]
pub fn remaining_capacity_waiters(previous: usize) -> usize {
    if previous == 0 {
        0
    } else {
        previous - 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PRIORITY_WAIT_CAP_NANOS: u64 = 250_000_000;

/// Preserve the smaller configured timeout or the priority wait cap.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bounded_capacity_wait_rule(configured, result),
))]
pub fn bounded_capacity_wait(configured: u128) -> u64 {
    if configured < PRIORITY_WAIT_CAP_NANOS as u128 {
        configured as u64
    } else {
        PRIORITY_WAIT_CAP_NANOS
    }
}

/// A request permit belongs to the same authority and the request semaphore.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    proves_capacity_request_rule(kind, same_authority, result),
))]
pub fn proves_capacity_request(kind: RuntimeCapacityKind, same_authority: bool) -> bool {
    same_authority && matches!(kind, RuntimeCapacityKind::Request)
}

/// Identify the request semaphore and its associated observations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    request_capacity_kind_rule(kind, result),
))]
pub fn request_capacity_kind(kind: RuntimeCapacityKind) -> bool {
    matches!(kind, RuntimeCapacityKind::Request)
}
