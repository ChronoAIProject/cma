//! Decide which turn and which first message the Stop of an owner settles.

use crate::first_message::delivery::delivery_ended;
use crate::first_message_shape::FirstMessageDelivery;
use crate::lease::MajorOpKind;
use crate::status::AgentStatus;
use crate::store::AgentStopReason;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_stop_spec.rs");

// Rule — Only a Stop that the owner requested, and that holds the lease of a stopping Agent, ends the active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures stopped_turn_rule(status, requested, lease, active, ended)))]
pub fn stopped_turn(
    status: AgentStatus,
    requested: Option<&AgentStopReason>,
    lease: Option<MajorOpKind>,
    active: Option<u64>,
) -> Option<u64> {
    let by_owner = match requested {
        Some(reason) => matches!(reason, AgentStopReason::Owner),
        None => false,
    };
    let holds_lease = match lease {
        Some(kind) => matches!(kind, MajorOpKind::StopAgent),
        None => false,
    };
    if matches!(status, AgentStatus::Stopping) && by_owner && holds_lease {
        active
    } else {
        None
    }
}

// Rule — An ended turn settles the first message only while the message is open and belongs to that turn.
#[cfg_attr(verus_keep_ghost, verus_spec(settles => ensures interrupted_message_rule(state, turn, ended, settles)))]
pub fn interrupted_message(
    state: FirstMessageDelivery,
    turn: Option<u64>,
    ended: Option<u64>,
) -> bool {
    match (turn, ended) {
        (Some(turn), Some(ended)) => turn == ended && !delivery_ended(state),
        _ => false,
    }
}
