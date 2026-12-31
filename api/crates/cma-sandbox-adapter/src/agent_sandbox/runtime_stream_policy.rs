//! Admission and I/O decisions for an owned native runtime stream.

use cma_runtime_wire::runtime_failure::capacity::{RuntimeCapacityKind, RuntimeWorkloadClass};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_stream_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OPEN_BUDGET_NANOS: u64 = 10_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RuntimeStreamKind {
    Request,
    Conversation,
    ContinuityConversation,
    Desktop,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StreamUpgradeRefusal {
    Capacity,
    Rejected,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_admission_rule(kind, result)))]
pub fn runtime_stream_admission(
    kind: RuntimeStreamKind,
) -> (RuntimeCapacityKind, RuntimeWorkloadClass) {
    match kind {
        RuntimeStreamKind::Request => {
            (RuntimeCapacityKind::Request, RuntimeWorkloadClass::Ordinary)
        }
        RuntimeStreamKind::Conversation | RuntimeStreamKind::Desktop => {
            (RuntimeCapacityKind::Stream, RuntimeWorkloadClass::Ordinary)
        }
        RuntimeStreamKind::ContinuityConversation => (
            RuntimeCapacityKind::Stream,
            RuntimeWorkloadClass::Continuity,
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_remaining_rule(elapsed_nanos, result)))]
pub fn runtime_stream_remaining(elapsed_nanos: u128) -> u64 {
    if elapsed_nanos >= OPEN_BUDGET_NANOS as u128 {
        0
    } else {
        OPEN_BUDGET_NANOS - elapsed_nanos as u64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_upgrade_refusal_rule(status, result)))]
pub fn runtime_stream_upgrade_refusal(status: u16) -> StreamUpgradeRefusal {
    match status {
        429 => StreamUpgradeRefusal::Capacity,
        400 | 401 | 403 | 405 | 422 => StreamUpgradeRefusal::Rejected,
        _ => StreamUpgradeRefusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_terminal_rule(closed, failed, terminal, result)))]
pub fn runtime_stream_terminal(closed: bool, failed: bool, terminal: Option<bool>) -> (bool, bool) {
    match terminal {
        Some(success) => (true, !success),
        None => (closed, failed),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_refuses_io_rule(closed, failed, writing, result)))]
pub fn runtime_stream_refuses_io(closed: bool, failed: bool, writing: bool) -> bool {
    failed || writing && closed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_stream_eof_rule(completed, before, after, remaining, result)))]
pub fn runtime_stream_eof(completed: bool, before: usize, after: usize, remaining: usize) -> bool {
    completed && before == after && remaining > 0
}
