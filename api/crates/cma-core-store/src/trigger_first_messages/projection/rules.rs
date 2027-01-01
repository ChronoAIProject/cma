//! Decide whether the end of a command also closes its first message.
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Only a first message whose command has ended without a dispatch is closed here. After a dispatch the turn itself reports the end.
#[cfg_attr(verus_keep_ghost, verus_spec(closes => ensures undispatched_message_rule(has_ended, was_dispatched, is_first, closes)))]
pub fn closes_message(has_ended: bool, was_dispatched: bool, is_first: bool) -> bool {
    has_ended && !was_dispatched && is_first
}

// Rule — Only a message that still waits in the queue is closed here. Every later state has its own evidence already.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures undispatched_state_rule(state, waits)))]
pub fn waits_for_dispatch(state: FirstMessageDelivery) -> bool {
    match state {
        FirstMessageDelivery::Queued => true,
        FirstMessageDelivery::DispatchFenced
        | FirstMessageDelivery::WriteConfirmed
        | FirstMessageDelivery::ExecutionObserved
        | FirstMessageDelivery::Completed
        | FirstMessageDelivery::Failed
        | FirstMessageDelivery::RecoveryRequired => false,
    }
}
