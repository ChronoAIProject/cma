#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decision_rules_spec.rs");

// Rule — Drop incomplete or unbounded incarnations, retaining the exact container and restart count.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_incarnation_rule(runtime, pod, container, restarts, result)))]
pub fn receiver_incarnation<'a>(
    runtime: &str,
    pod: &str,
    container: Option<&'a str>,
    restarts: Option<i32>,
) -> Option<(&'a str, i32)> {
    let runtime_bytes = runtime.as_bytes().len();
    let pod_bytes = pod.as_bytes().len();
    match (container, restarts) {
        (Some(container), Some(restarts)) => {
            let container_bytes = container.as_bytes().len();
            if runtime_bytes != 0
                && runtime_bytes <= 512
                && pod_bytes != 0
                && pod_bytes <= 512
                && container_bytes != 0
                && container_bytes <= 512
                && restarts >= 0
            {
                Some((container, restarts))
            } else {
                None
            }
        }
        _ => None,
    }
}

// Rule — Retain all four fields of a complete native receiver without exchanging runtime and Pod identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_key(runtime, pod, container, restarts, result)))]
pub fn native_receiver_key<'a>(
    runtime: &'a str,
    pod: &'a str,
    container: Option<&'a str>,
    restarts: Option<i32>,
) -> Option<(&'a str, &'a str, &'a str, i32)> {
    let (id, count) = receiver_incarnation(runtime, pod, container, restarts)?;
    Some((runtime, pod, id, count))
}

// Rule — Any live overlapping negotiation makes previously retained uncertainty permanent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == overlapping_negotiations(uncertain, active)))]
pub fn retain_overlap(uncertain: bool, active: usize) -> bool {
    uncertain || active != 0
}

// Rule — Preserve previous confirmation and any observation or lost correlation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == confirmation_evidence(previous, observed, uncertain)))]
pub fn retained_confirmation(previous: bool, observed: bool, uncertain: bool) -> bool {
    previous || observed || uncertain
}

// Rule — A sent confirmation marks only its own channel unless this receiver has a success.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_confirmation(previous, succeeded, result)))]
pub fn confirmed_history(previous: (bool, bool), succeeded: bool) -> (bool, bool) {
    (true, retained_confirmation(previous.1, succeeded, false))
}

// Rule — Merge the first rejection with later observations, retaining each channel independently.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_snapshot(first, history, uncertain, result)))]
pub fn failure_history(
    first: (bool, bool),
    history: (bool, bool),
    uncertain: bool,
) -> (bool, bool) {
    (
        retained_confirmation(first.0, history.0, uncertain),
        retained_confirmation(first.1, history.1, uncertain),
    )
}

// Rule — Merge only observed history, preserving the sent and confirmed channels independently.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures failure_history_lookup(first, lookup, uncertain, result),
))]
pub fn failure_history_from_lookup(
    first: (bool, bool),
    lookup: Option<(bool, bool)>,
    uncertain: bool,
) -> (bool, bool) {
    let observed = match lookup {
        Some(history) => history,
        None => (false, false),
    };
    failure_history(first, observed, uncertain)
}

// Rule — Insert a new receiver below capacity and update an existing receiver even at capacity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == receiver_history_capacity(count, same_receiver)))]
pub fn track_receiver(count: usize, same_receiver: bool) -> bool {
    count < 64 || same_receiver
}

// Rule — Reserve space only for new receivers and preserve each recorded success across later sends.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_history_update(count, history, succeeded, result)))]
pub fn confirmation_update(
    count: usize,
    history: Option<(bool, bool)>,
    succeeded: bool,
) -> Option<(bool, bool)> {
    if !track_receiver(count, history.is_some()) {
        return None;
    }
    let previous = match history {
        Some(entry) => entry,
        None => (false, false),
    };
    Some(confirmed_history(previous, succeeded))
}

// Rule — Write only the original receiver key and its admitted confirmation history.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures confirmation_entry_rule(receiver, count, history, succeeded, result),
))]
pub fn confirmation_entry<T>(
    receiver: Option<&T>,
    count: usize,
    history: Option<(bool, bool)>,
    succeeded: bool,
) -> Option<(&T, (bool, bool))> {
    let receiver = receiver?;
    let updated = confirmation_update(count, history, succeeded)?;
    Some((receiver, updated))
}

// Rule — The initial failure is immutable under later or competing reports.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == initial_failure_slot(current)))]
pub fn may_record_first<T>(current: Option<&T>) -> bool {
    current.is_none()
}

// Rule — Preserve uncertainty and advance the exact active negotiation count by one.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures begin_negotiation_rule(uncertain, active, plan),
))]
pub fn begin_negotiation(uncertain: bool, active: usize) -> (bool, Option<usize>) {
    (retain_overlap(uncertain, active), active.checked_add(1))
}

// Rule — Release one active negotiation only when one is held.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures end_negotiation_rule(active, next),
))]
pub fn end_negotiation(active: usize) -> Option<usize> {
    active.checked_sub(1)
}
