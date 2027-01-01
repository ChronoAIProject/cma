//! Decide admission and teardown from the original physical session observations.
#[cfg(verus_keep_ghost)]
use crate::receiver_renewal::renewal_pod_rule;
use crate::receiver_renewal::{matches_renewal_pod, RenewalPod};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_session_admission_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReserveAdmission {
    Available,
    WaitExiting,
    Refused,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures ordinary_session_reserve_rule(total, live, ordinary, limit, route)))]
pub fn ordinary_session_reserve(
    total: usize,
    live: usize,
    ordinary: usize,
    limit: usize,
) -> ReserveAdmission {
    if live >= limit {
        if total > live && ordinary < limit {
            ReserveAdmission::WaitExiting
        } else {
            ReserveAdmission::Refused
        }
    } else if total >= limit {
        ReserveAdmission::WaitExiting
    } else {
        ReserveAdmission::Available
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EphemeralAdmission {
    Acquire,
    NeedEvict,
    Wait,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures ephemeral_session_admission_rule(busy, allocated, class_limit, physical_limit, route)))]
pub fn ephemeral_session_admission(
    busy: usize,
    allocated: usize,
    class_limit: usize,
    physical_limit: usize,
) -> EphemeralAdmission {
    if busy >= class_limit {
        EphemeralAdmission::Wait
    } else if allocated >= physical_limit {
        EphemeralAdmission::NeedEvict
    } else {
        EphemeralAdmission::Acquire
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosingState {
    Active,
    Closing,
    Finished,
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures pooled_mark_closing_rule(previous, next)))]
pub fn pooled_mark_closing(previous: ClosingState) -> Option<ClosingState> {
    match previous {
        ClosingState::Active => Some(ClosingState::Closing),
        ClosingState::Closing | ClosingState::Finished => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(transition => ensures pooled_finish_teardown_rule(previous, transition)))]
pub fn pooled_finish_teardown(previous: ClosingState) -> (ClosingState, bool) {
    (
        ClosingState::Finished,
        matches!(previous, ClosingState::Closing),
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SessionObservation {
    pub id: u64,
    pub busy: bool,
    pub exiting: bool,
    pub ordinary: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(counts => ensures session_busy_counts_rule(observations@, exclude, counts)))]
pub fn session_busy_counts(
    observations: &[SessionObservation],
    exclude: Option<u64>,
) -> (usize, usize, usize) {
    let mut index = 0usize;
    let mut total = 0usize;
    let mut live = 0usize;
    let mut ordinary = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations@.len(), total <= index, live <= index, ordinary <= index,
            (total as int, live as int, ordinary as int) == busy_prefix(observations@, exclude, index as int),
        decreases observations@.len() - index,
    ))]
    while index < observations.len() {
        let observation = observations[index];
        if exclude != Some(observation.id) && observation.busy {
            total += 1;
            if !observation.exiting {
                live += 1;
                if observation.ordinary {
                    ordinary += 1;
                }
            }
        }
        index += 1;
    }
    (total, live, ordinary)
}

#[cfg_attr(verus_keep_ghost, verus_spec(replaces => ensures native_session_replaces_rule(rows@, expected, replaces)))]
pub fn native_session_replaces(rows: &[RenewalPod<'_>], expected: RenewalPod<'_>) -> bool {
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(), forall |i: int| 0 <= i < index ==> !session_replacement(#[trigger] rows@[i], expected),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row.handle == expected.handle && !matches_renewal_pod(row, expected) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(session_replacement(rows@[index as int], expected));
                assert(exists |i: int| 0 <= i < rows@.len() && session_replacement(#[trigger] rows@[i], expected));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures native_session_contains_rule(rows@, expected, found)))]
pub fn native_session_contains(rows: &[RenewalPod<'_>], expected: RenewalPod<'_>) -> bool {
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(), forall |i: int| 0 <= i < index ==> !renewal_pod_rule(#[trigger] rows@[i], expected),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        if matches_renewal_pod(rows[index], expected) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(renewal_pod_rule(rows@[index as int], expected));
                assert(exists |i: int| 0 <= i < rows@.len() && renewal_pod_rule(#[trigger] rows@[i], expected));
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(compatible => ensures native_session_compatible_rule(rows@, captured@, current, compatible)))]
pub fn native_session_compatible(
    rows: &[RenewalPod<'_>],
    captured: &[RenewalPod<'_>],
    current: RenewalPod<'_>,
) -> bool {
    let mut index = 0usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows@.len(), forall |i: int| 0 <= i < index ==> session_compatible(#[trigger] rows@[i], captured@, current),
        decreases rows@.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row.handle == current.handle
            && !matches_renewal_pod(row, current)
            && !native_session_contains(captured, row)
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!session_compatible(rows@[index as int], captured@, current));
            }
            return false;
        }
        index += 1;
    }
    true
}

/// Ordered observations from one candidate lane. Absent means the earlier
/// observation already excluded the lane, so the later field was not read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct IdleSiblingObservation {
    pub same_runtime: bool,
    pub can_borrow: Option<bool>,
    pub same_identity: Option<bool>,
    pub same_binding: Option<bool>,
    pub reusable: Option<bool>,
    pub idle: Option<bool>,
    pub live_connection: Option<bool>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures idle_sibling_admission_rule(row, admitted)))]
pub fn idle_sibling_admitted(row: IdleSiblingObservation) -> bool {
    row.same_runtime
        && matches!(row.can_borrow, Some(true))
        && matches!(row.same_identity, Some(true))
        && matches!(row.same_binding, Some(true))
        && matches!(row.reusable, Some(true))
        && matches!(row.idle, Some(true))
        && matches!(row.live_connection, Some(true))
}
