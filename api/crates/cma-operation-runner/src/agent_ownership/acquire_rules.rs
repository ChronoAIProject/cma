//! Decide whether a member may acquire an Agent and what the wait for its write means.

use crate::ownership::{lease_span_is_live, same_owner, OwnerIdentity};
use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acquire_rules_spec.rs");

/// How a request gets the single turn for one Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTurn {
    Taken,
    Wait,
    Refuse,
}

/// What an acquisition does with the owner that this process still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedOwner {
    Reuse,
    Replace,
    Refuse,
}

/// Whether a request may start a new acquisition write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshAcquisition {
    Start,
    AskDeferral,
    Leave,
    Refuse(&'static str),
}

/// What the wait for an acquisition write returned.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcquisitionWait<Outcome> {
    Settled(Outcome),
    Keep,
    Refuse(OwnershipError),
}

/// Whether a request may publish the grant that it waited for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantPublication {
    Publish,
    ReadBack,
    Withhold,
}

/// Rule — Only a serving member acquires. Every other request is refused as stale.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures serving_acquisition_result(ready, admitted)))]
pub fn acquisition_needs_a_serving_member(ready: bool) -> Result<(), OwnershipError> {
    if ready {
        Ok(())
    } else {
        Err(OwnershipError::Stale)
    }
}

/// Rule — A free Agent is taken at once. A busy one is waited for only by a request that wants its published owner.
#[cfg_attr(verus_keep_ghost, verus_spec(turn => ensures agent_turn_result(free, may_wait, turn)))]
pub fn agent_turn(free: bool, may_wait: bool) -> AgentTurn {
    if free {
        AgentTurn::Taken
    } else if may_wait {
        AgentTurn::Wait
    } else {
        AgentTurn::Refuse
    }
}

/// Rule — After its wait a request goes on unless the member was found not to serve. A request for a known owner does not ask.
#[cfg_attr(verus_keep_ghost, verus_spec(goes_on => ensures waited_turn_result(ready, goes_on)))]
pub fn waiter_goes_on(ready: Option<bool>) -> bool {
    match ready {
        Some(serving) => serving,
        None => true,
    }
}

/// Rule — A current owner is reused. One that is confirmed to be retiring is replaced, and every other retained owner refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(owner => ensures retained_owner_result(current, retiring, owner)))]
pub fn retained_owner(current: bool, retiring: Option<bool>) -> RetainedOwner {
    match (current, retiring) {
        (true, _) => RetainedOwner::Reuse,
        (false, Some(true)) => RetainedOwner::Replace,
        (false, _) => RetainedOwner::Refuse,
    }
}

/// Rule — A request that waited starts nothing. Otherwise a skipped heartbeat, an unsettled receiver and a deferred cleanup refuse in this order, and the deferral is asked for last.
#[cfg_attr(verus_keep_ghost, verus_spec(fresh => ensures fresh_acquisition_result(waited, skipped, quiescent, deferred, fresh)))]
pub fn fresh_acquisition(
    waited: bool,
    skipped: u32,
    quiescent: bool,
    deferred: Option<bool>,
) -> FreshAcquisition {
    if waited {
        FreshAcquisition::Leave
    } else if skipped > 0 {
        FreshAcquisition::Refuse("heartbeat_skipped")
    } else if !quiescent {
        FreshAcquisition::Refuse("receiver_not_quiescent")
    } else {
        match deferred {
            None => FreshAcquisition::AskDeferral,
            Some(true) => FreshAcquisition::Refuse("receiver_cleanup_deferred"),
            Some(false) => FreshAcquisition::Start,
        }
    }
}

/// Rule — A write starts only under a live member lease, without a drain, a failure, a hold or a skipped heartbeat. The first of them that fails names the refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures start_refusal_result(member_ns, draining, failed, held, skipped, refusal)))]
pub fn start_refusal(
    member_ns: i128,
    draining: bool,
    failed: bool,
    held: bool,
    skipped: u32,
) -> Option<&'static str> {
    if !lease_span_is_live(member_ns) {
        Some("member_deadline")
    } else if draining {
        Some("coordinator_draining")
    } else if failed {
        Some("coordinator_failed")
    } else if held {
        Some("dependency_hold")
    } else if skipped > 0 {
        Some("heartbeat_skipped")
    } else {
        None
    }
}

/// Rule — A replacement needs the slot that still holds the old owner. A new Agent needs a free place, and a known one keeps its own.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures slot_refusal_result(holds_old, known, slots, capacity, refusal)))]
pub fn slot_refusal(
    holds_old: Option<bool>,
    known: bool,
    slots: usize,
    capacity: usize,
) -> Option<&'static str> {
    match holds_old {
        Some(true) => None,
        Some(false) => Some("retained_slot_changed"),
        None => {
            if !known && slots >= capacity {
                Some("owner_capacity")
            } else {
                None
            }
        }
    }
}

/// Rule — A finished write is settled as it is. If the store is unavailable and failures are contained, the write is kept. Every other error refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(wait => ensures acquisition_wait_result(joined, contained, wait)))]
pub fn acquisition_wait<Outcome>(
    joined: Result<Outcome, OwnershipError>,
    contained: bool,
) -> AcquisitionWait<Outcome> {
    match joined {
        Ok(outcome) => AcquisitionWait::Settled(outcome),
        Err(OwnershipError::Unavailable(cause)) => {
            if contained {
                AcquisitionWait::Keep
            } else {
                AcquisitionWait::Refuse(OwnershipError::Unavailable(cause))
            }
        }
        Err(error) => AcquisitionWait::Refuse(error),
    }
}

/// Rule — A kept write may be read back later only if its first request timed out and no old receiver is held.
#[cfg_attr(verus_keep_ghost, verus_spec(marked => ensures marked_wait_result(first, receiver_held, marked)))]
pub fn wait_allows_readback(first: bool, receiver_held: bool) -> bool {
    first && !receiver_held
}

/// Rule — The first request publishes. A later one publishes only the exact owner that it named, or reads the store if it named none and no old receiver is held.
#[cfg_attr(verus_keep_ghost, verus_spec(publication => ensures grant_publication_result(first, named, granted, receiver_held, publication)))]
pub fn grant_publication(
    first: bool,
    named: Option<OwnerIdentity<'_>>,
    granted: Option<OwnerIdentity<'_>>,
    receiver_held: bool,
) -> GrantPublication {
    if first {
        return GrantPublication::Publish;
    }
    match (named, granted) {
        (Some(named), Some(granted)) => {
            if same_owner(granted, named) {
                GrantPublication::Publish
            } else {
                GrantPublication::Withhold
            }
        }
        (Some(_), None) => GrantPublication::Withhold,
        (None, _) => {
            if receiver_held {
                GrantPublication::Withhold
            } else {
                GrantPublication::ReadBack
            }
        }
    }
}

/// Rule — A late grant is published only by a polling maintenance step, only for an Agent without a held owner and only if the store confirmed it.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures late_grant_result(polling, held, confirmed, holds)))]
pub fn late_grant_is_published(polling: bool, held: bool, confirmed: bool) -> bool {
    polling && !held && confirmed
}
