//! Read custody and subscriber allocation for the shared Observer.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_subscription_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OBSERVED_AGENTS: usize = 256;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OBSERVERS: usize = 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionScope {
    Refused,
    InspectIncarnation,
    Allowed,
}

// Rule — Only a live scope for the same Agent may inspect the authorized incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(scope =>
    ensures observation_subscription_scope_rule(live, held_agent, held_created, requested_agent, requested_created, scope)
))]
pub fn observation_subscription_scope(
    live: Option<bool>,
    held_agent: &str,
    held_created: &str,
    requested_agent: &str,
    requested_created: Option<Option<&str>>,
) -> SubscriptionScope {
    if !matches!(live, Some(true)) || held_agent != requested_agent {
        return SubscriptionScope::Refused;
    }
    match requested_created {
        None => SubscriptionScope::InspectIncarnation,
        Some(Some(created)) if created == held_created => SubscriptionScope::Allowed,
        Some(_) => SubscriptionScope::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionSlot {
    Refused,
    InspectLane,
    Allocated(u64),
}

// Rule — A slot permits the exact successor only below the subscriber cap and with space for the lane.
#[cfg_attr(verus_keep_ghost, verus_spec(slot =>
    ensures observation_subscription_slot_rule(subscribers, lane, last_id, slot)
))]
pub fn observation_subscription_slot(
    subscribers: usize,
    lane: Option<(bool, usize)>,
    last_id: u64,
) -> SubscriptionSlot {
    if subscribers >= MAX_OBSERVERS {
        return SubscriptionSlot::Refused;
    }
    let Some((exists, agents)) = lane else {
        return SubscriptionSlot::InspectLane;
    };
    if !exists && agents >= MAX_OBSERVED_AGENTS {
        return SubscriptionSlot::Refused;
    }
    match last_id.checked_add(1) {
        Some(id) => SubscriptionSlot::Allocated(id),
        None => SubscriptionSlot::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionCurrent {
    Ended,
    InspectCustody,
    Current,
}

// Rule — A subscription with a prior error ends before inspecting its custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_subscription_current_rule(notice_error, lost, result)
))]
pub fn observation_subscription_current(
    notice_error: bool,
    lost: Option<bool>,
) -> SubscriptionCurrent {
    if notice_error {
        return SubscriptionCurrent::Ended;
    }
    match lost {
        None => SubscriptionCurrent::InspectCustody,
        Some(false) => SubscriptionCurrent::Current,
        Some(true) => SubscriptionCurrent::Ended,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionCustody {
    Lost,
    InspectStore,
    InspectNotice,
    Held,
}

// Rule — Shared custody needs a current lease, a ready Store and no infrastructure loss notice.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_subscription_custody_rule(live, ready, unavailable, result)
))]
pub fn observation_subscription_custody(
    live: bool,
    ready: Option<bool>,
    unavailable: Option<bool>,
) -> SubscriptionCustody {
    if !live {
        return SubscriptionCustody::Lost;
    }
    let Some(ready) = ready else {
        return SubscriptionCustody::InspectStore;
    };
    if !ready {
        return SubscriptionCustody::Lost;
    }
    match unavailable {
        None => SubscriptionCustody::InspectNotice,
        Some(false) => SubscriptionCustody::Held,
        Some(true) => SubscriptionCustody::Lost,
    }
}

// Rule — A live scope exposes the exact original Agent in that scope.
#[cfg_attr(verus_keep_ghost, verus_spec(routed =>
    ensures observation_routed_agent_rule(live, agent, routed)
))]
pub fn observation_routed_agent<Agent>(live: bool, agent: &Agent) -> Option<&Agent> {
    if live {
        Some(agent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationNotice<Header, Error> {
    Ended,
    Inspect,
    Deliver(Result<Header, Error>),
}

// Rule — Read a notice only for a current subscription and return the exact stored notice.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures observation_notice_rule(current, &observed, &step)
))]
pub fn observation_notice<Header, Error>(
    current: bool,
    observed: Option<Option<Result<Header, Error>>>,
) -> ObservationNotice<Header, Error> {
    if !current {
        return ObservationNotice::Ended;
    }
    match observed {
        None => ObservationNotice::Inspect,
        Some(None) => ObservationNotice::Ended,
        Some(Some(notice)) => ObservationNotice::Deliver(notice),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationLaneRetirement {
    Replace(Option<bool>),
    Released(Option<usize>),
}

// Rule — Replace an existing stale lane, or retire an existing lane after its last subscriber leaves.
#[cfg_attr(verus_keep_ghost, verus_spec(retire =>
    ensures observation_lane_retirement_rule(observed, retire)
))]
pub fn observation_lane_retirement(observed: ObservationLaneRetirement) -> bool {
    match observed {
        ObservationLaneRetirement::Replace(current) => matches!(current, Some(false)),
        ObservationLaneRetirement::Released(remaining) => matches!(remaining, Some(0)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ObservationSubscriberChange {
    Added,
    Removed(usize),
}

// Rule — Add one subscriber or deduct the exact number removed with the registry lock held.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures observation_subscriber_count_rule(total, change, next)
))]
pub fn observation_subscriber_count(
    total: usize,
    change: ObservationSubscriberChange,
) -> Option<usize> {
    match change {
        ObservationSubscriberChange::Added => total.checked_add(1),
        ObservationSubscriberChange::Removed(count) => total.checked_sub(count),
    }
}

// Rule — A retained lane permits a hint for the exact Agent requested.
#[cfg_attr(verus_keep_ghost, verus_spec(hint =>
    ensures observation_lane_hint_rule(retained, agent, hint)
))]
pub fn observation_lane_hint<Agent>(retained: bool, agent: &Agent) -> Option<&Agent> {
    if retained {
        Some(agent)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ObservationAbortHint<'a, Task> {
    NoTask,
    Abort(&'a Task),
}

// Rule — Abort precisely the hint task retained by the lane being dropped, when one is present.
#[cfg_attr(verus_keep_ghost, verus_spec(action =>
    ensures observation_abort_hint_rule(observed, &action),
))]
pub fn observation_abort_hint<Task>(observed: Option<&Task>) -> ObservationAbortHint<'_, Task> {
    match observed {
        Some(task) => ObservationAbortHint::Abort(task),
        None => ObservationAbortHint::NoTask,
    }
}
