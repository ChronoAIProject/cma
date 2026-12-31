//! Decide what a member may still do with its confirmed lease and its view of the others.

use super::{coordinator_lifecycle::Lifecycle, HeartbeatError, OwnershipError};
use crate::ownership::RenewalMemberState;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readiness_rules_spec.rs");

/// What a legacy heartbeat does with the local lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyHeartbeatStep {
    Stop,
    Refuse,
    Extend,
}

/// What a confirmed membership sample does to the published view.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPublication {
    Suppress,
    CheckOnly,
    Publish,
}

/// What a grant does with the view it finds after waiting for maintenance.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantView {
    Refuse,
    Reuse,
    Refresh,
}

/// What a lifecycle renewal does with one captured claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePublication {
    Keep,
    Withdraw,
    Confirm,
}

/// How a returned lifecycle claim relates to the submitted ones.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleReply {
    Unsubmitted,
    Repeated,
    First,
}

/// Rule — A planned legacy stop counts only before the member lease ends.
#[cfg_attr(verus_keep_ghost, verus_spec(live => ensures live_planned_stop_result(draining, contained, failed, remaining_ns, live)))]
pub fn planned_stop_is_live(
    draining: bool,
    contained: bool,
    failed: bool,
    remaining_ns: i128,
) -> bool {
    draining && !contained && !failed && remaining_ns > 0
}

/// Rule — Maintenance goes on only while the process serves. A drain and a failure both end it.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures ended_maintenance_result(state, ended)))]
pub fn maintenance_has_ended(state: Lifecycle) -> bool {
    match state {
        Lifecycle::Serving => false,
        Lifecycle::Draining | Lifecycle::Failed => true,
    }
}

/// Rule — An Agent is untracked only if no slot carries its name, whatever the slot holds.
#[cfg_attr(verus_keep_ghost, verus_spec(untracked => ensures untracked_agent_result(candidate, slot, untracked)))]
pub fn agent_is_untracked(candidate: &str, slot: Option<&str>) -> bool {
    match slot {
        Some(held) => held != candidate,
        None => true,
    }
}

/// Rule — A membership expires only after its registration, at the exact end of its lease.
#[cfg_attr(verus_keep_ghost, verus_spec(expired => ensures expired_membership_result(registered_ns, expired)))]
pub fn membership_has_expired(registered_ns: Option<i128>) -> bool {
    match registered_ns {
        Some(remaining_ns) => remaining_ns <= 0,
        None => false,
    }
}

/// Rule — A prompt may wait for another member only with a placement, a trusted observation, no local slot and a live confirmed view.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures waiting_prompt_result(placed, observing, has_slot, view_ns, may)))]
pub fn prompt_may_wait(
    placed: bool,
    observing: bool,
    has_slot: bool,
    view_ns: Option<i128>,
) -> bool {
    match view_ns {
        Some(remaining_ns) => placed && observing && !has_slot && remaining_ns > 0,
        None => false,
    }
}

/// Rule — A sample age is kept in signed milliseconds and stops at the largest value.
#[cfg_attr(verus_keep_ghost, verus_spec(age => ensures sample_age_result(elapsed_ms, age)))]
pub fn sample_age_ms(elapsed_ms: u128) -> i64 {
    if elapsed_ms > i64::MAX as u128 {
        i64::MAX
    } else {
        elapsed_ms as i64
    }
}

/// Rule — A store timeout is charged to the local lease only if that lease ended first and has already ended.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures local_lease_first_result(store_after_local_ns, local_ns, failure, first)))]
pub fn local_lease_ended_first(
    store_after_local_ns: i128,
    local_ns: i128,
    failure: Option<&HeartbeatError>,
) -> bool {
    matches!(failure, Some(HeartbeatError::Deadline)) && store_after_local_ns > 0 && local_ns <= 0
}

/// Rule — A legacy heartbeat extends the lease only of a running member. A planned stop before expiry ends quietly, and everything else is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures legacy_heartbeat_step_result(draining, contained, failed, remaining_ns, step)))]
pub fn legacy_heartbeat_step(
    draining: bool,
    contained: bool,
    failed: bool,
    remaining_ns: i128,
) -> LegacyHeartbeatStep {
    if failed || remaining_ns <= 0 {
        LegacyHeartbeatStep::Refuse
    } else if !draining {
        LegacyHeartbeatStep::Extend
    } else if contained {
        LegacyHeartbeatStep::Refuse
    } else {
        LegacyHeartbeatStep::Stop
    }
}

/// Rule — A draining member checks every sample but publishes none. Otherwise only a strictly older sample is ignored.
#[cfg_attr(verus_keep_ghost, verus_spec(publication => ensures view_publication_result(previous_ahead_ns, draining, publication)))]
pub fn view_publication(previous_ahead_ns: i128, draining: bool) -> ViewPublication {
    if draining {
        ViewPublication::CheckOnly
    } else if previous_ahead_ns > 0 {
        ViewPublication::Suppress
    } else {
        ViewPublication::Publish
    }
}

/// Rule — A view ends with the first lease that ends. The earliest entry wins a tie.
#[cfg_attr(verus_keep_ghost, verus_spec(first => ensures earliest_end_result(ends_ns@, first)))]
pub fn earliest_end(ends_ns: &[i128]) -> Option<usize> {
    if ends_ns.len() == 0 {
        return None;
    }
    let mut first = 0;
    let mut index = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= index <= ends_ns.len(), first < index,
            forall|i: int| 0 <= i < index ==> ends_ns@[first as int] <= #[trigger] ends_ns@[i],
            forall|i: int| 0 <= i < first ==> ends_ns@[first as int] < #[trigger] ends_ns@[i],
        decreases ends_ns.len() - index,
    ))]
    while index < ends_ns.len() {
        if ends_ns[index] < ends_ns[first] {
            first = index;
        }
        index += 1;
    }
    Some(first)
}

/// Rule — Routing changes only with a live view, and only if the eligible members differ from the confirmed ones or none were confirmed.
#[cfg_attr(verus_keep_ghost, verus_spec(changed => ensures routing_change_result(live, confirmed, eligible, changed)))]
pub fn routing_has_changed(live: bool, confirmed: Option<&[&str]>, eligible: &[&str]) -> bool {
    if !live {
        return false;
    }
    let known = match confirmed {
        Some(known) => known,
        None => return true,
    };
    if known.len() != eligible.len() {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant live, confirmed == Some(known), index <= eligible.len(), known.len() == eligible.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] known@[i]@ == eligible@[i]@,
        decreases eligible.len() - index,
    ))]
    while index < eligible.len() {
        if known[index] != eligible[index] {
            return true;
        }
        index += 1;
    }
    false
}

/// Rule — A failed or expired member admits no renewal. A draining one may only stop as planned, and a serving one renews its owners that are not obsolete.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures renewal_member_result(failed, remaining_ns, draining, contained, obsolete, state)))]
pub fn renewal_member(
    failed: bool,
    remaining_ns: i128,
    draining: bool,
    contained: bool,
    obsolete: bool,
) -> RenewalMemberState {
    if failed || remaining_ns <= 0 {
        RenewalMemberState::Unavailable
    } else if draining {
        RenewalMemberState::Draining {
            planned_legacy_stop: !contained,
            obsolete,
        }
    } else {
        RenewalMemberState::Serving { obsolete }
    }
}

/// Rule — After waiting for maintenance only a serving member goes on. It reuses a confirmed view only with more than the requested minimum left.
#[cfg_attr(verus_keep_ghost, verus_spec(view => ensures grant_view_result(serving, confirmed_ns, minimum_ns, view)))]
pub fn grant_view(serving: bool, confirmed_ns: Option<u128>, minimum_ns: u128) -> GrantView {
    if !serving {
        return GrantView::Refuse;
    }
    match confirmed_ns {
        Some(remaining_ns) if remaining_ns > minimum_ns => GrantView::Reuse,
        _ => GrantView::Refresh,
    }
}

/// Rule — A grant reads the final view unless its own member renewal was skipped.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures final_view_read_result(member_renewed, may)))]
pub fn grant_may_read_view(member_renewed: Option<bool>) -> bool {
    match member_renewed {
        Some(renewed) => renewed,
        None => true,
    }
}

/// Rule — A deadline counts only if it is known and still ahead.
#[cfg_attr(verus_keep_ghost, verus_spec(ahead => ensures known_deadline_result(until_ns, ahead)))]
pub fn deadline_is_ahead(until_ns: Option<i128>) -> bool {
    match until_ns {
        Some(remaining_ns) => remaining_ns > 0,
        None => false,
    }
}

/// Rule — A lifecycle claim is tracked only by the serving member that owns it.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures tracked_claim_result(owner, member, serving, may)))]
pub fn claim_may_be_tracked(owner: &str, member: &str, serving: bool) -> bool {
    owner == member && serving
}

/// Rule — A renewal reply must name a submitted claim, and each claim only once.
#[cfg_attr(verus_keep_ghost, verus_spec(reply => ensures lifecycle_reply_result(submitted, seen, reply)))]
pub fn lifecycle_reply(submitted: bool, seen: bool) -> LifecycleReply {
    if !submitted {
        LifecycleReply::Unsubmitted
    } else if seen {
        LifecycleReply::Repeated
    } else {
        LifecycleReply::First
    }
}

/// Rule — A renewal touches only the registration and the claim that it captured. Without a reply that claim is withdrawn.
#[cfg_attr(verus_keep_ghost, verus_spec(publication => ensures lifecycle_publication_result(same_registration, same_claim, replied, publication)))]
pub fn lifecycle_publication(
    same_registration: bool,
    same_claim: bool,
    replied: bool,
) -> LifecyclePublication {
    if !same_registration || !same_claim {
        LifecyclePublication::Keep
    } else if replied {
        LifecyclePublication::Confirm
    } else {
        LifecyclePublication::Withdraw
    }
}

/// Rule — A heartbeat without an answer at its write cutoff has passed its deadline. Every answer is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures heartbeat_answer_result(answer, end)))]
pub fn heartbeat_answer<Sample>(
    answer: Option<Result<Sample, HeartbeatError>>,
) -> Result<Sample, HeartbeatError> {
    match answer {
        Some(answer) => answer,
        None => Err(HeartbeatError::Deadline),
    }
}

/// Rule — A passed deadline is an unavailable store under the given message. A store error is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures heartbeat_refused_as_result(error, message, refusal)))]
pub fn heartbeat_refused_as(error: HeartbeatError, message: String) -> OwnershipError {
    match error {
        HeartbeatError::Deadline => OwnershipError::Unavailable(message),
        HeartbeatError::Store(error) => error,
    }
}
