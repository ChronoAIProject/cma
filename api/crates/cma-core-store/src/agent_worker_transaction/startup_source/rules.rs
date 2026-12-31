//! Whether a started Agent may still be published from the row that this transaction read.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A start continues only while nobody asked it to stop, and before its lease and its deadline end.
#[cfg_attr(verus_keep_ghost, verus_spec(continues => ensures ready_start_rule(stop_asked, live, continues)))]
pub fn start_continues(stop_asked: bool, live: bool) -> bool {
    !stop_asked && live
}

// Rule — The row still holds the claimed operation under the claimed receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures ready_claim_rule(operation, receiver, held)))]
pub fn claim_held(operation: bool, receiver: bool) -> bool {
    operation && receiver
}

// Rule — The Agent is the claimed one, or differs from it only by the titles that its owner set.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures ready_record_rule(same, titled, accepted)))]
pub fn record_accepted(same: bool, titled: bool) -> bool {
    same || titled
}

// Rule — The first command and its hold are those of the claim, and an admitted command still waits for this start.
#[cfg_attr(verus_keep_ghost, verus_spec(waits => ensures ready_waiting_rule(same, admitted, pending, hold, waits)))]
pub fn command_waits(same: bool, admitted: bool, pending: bool, hold: bool) -> bool {
    same && (!admitted || pending) && hold
}
