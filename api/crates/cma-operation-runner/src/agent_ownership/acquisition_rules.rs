//! Decide who may take an Agent's owner row and what one settled attempt means.

use cma_sandbox_domain::ownership::PROTOCOL_VERSION;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acquisition_rules_spec.rs");

/// What the stored owner row leaves open to a candidate member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Incumbent {
    Candidate,
    Other,
    Open,
}

/// The slot that an acquisition reserves on the candidate member.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reservation {
    pub reclaims: bool,
    pub slots: i64,
}

/// The change that one ownership transaction makes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerChange {
    Acquire,
    Renew,
    Release,
}

/// How one transaction attempt ended at the store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptEnd<E> {
    Committed,
    KnownAbort(E),
    Unknown(E),
    Failed(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttemptStep<E> {
    Finish,
    Repeat(E),
    Unavailable(E),
}

/// Rule — A live owner keeps the Agent. The candidate gets its own live lease back. Another member's live row opens only after that member's termination is proved.
#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures incumbent_result(live, terminated, previous, instance, found)))]
pub fn incumbent(
    live: bool,
    terminated: bool,
    previous: Option<&str>,
    instance: &str,
) -> Incumbent {
    if !live {
        return Incumbent::Open;
    }
    match previous {
        Some(owner) if owner == instance => Incumbent::Candidate,
        _ if terminated => Incumbent::Open,
        _ => Incumbent::Other,
    }
}

/// Rule — A stored owner or a preferred member counts only if it is present and is the candidate itself.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures candidate_name_result(stored, instance, named)))]
pub fn names_candidate(stored: Option<&str>, instance: &str) -> bool {
    match stored {
        Some(name) => name == instance,
        None => false,
    }
}

/// Rule — A member or an owner row takes part only under the protocol version of this program.
#[cfg_attr(verus_keep_ghost, verus_spec(current => ensures current_protocol_result(stored, current)))]
pub fn protocol_is_current(stored: i64) -> bool {
    stored == PROTOCOL_VERSION as i64
}

/// Rule — After the seeding write, the permanent owner row exists if the write succeeded or failed only because the row was already there.
#[cfg_attr(verus_keep_ghost, verus_spec(exists => ensures seeded_row_result(duplicate, exists)))]
pub fn owner_row_exists(duplicate: Option<bool>) -> bool {
    match duplicate {
        Some(duplicate) => duplicate,
        None => true,
    }
}

/// Rule — The previous owner's member still holds a slot for this Agent. A reclaim by that member takes no new slot. Any other member takes exactly one.
#[cfg_attr(verus_keep_ghost, verus_spec(reservation => ensures reservation_result(previous, instance, reservation)))]
pub fn reservation(previous: Option<&str>, instance: &str) -> Reservation {
    match previous {
        Some(owner) if owner == instance => Reservation {
            reclaims: true,
            slots: 0,
        },
        _ => Reservation {
            reclaims: false,
            slots: 1,
        },
    }
}

/// Rule — A transfer releases the slot of the previous owner's member. A reclaim or a first acquisition releases none.
#[cfg_attr(verus_keep_ghost, verus_spec(releases => ensures prior_slot_result(previous, instance, releases)))]
pub fn releases_prior_slot(previous: Option<&str>, instance: &str) -> bool {
    match previous {
        Some(owner) => owner != instance,
        None => false,
    }
}

/// Rule — With an admission gate, a transfer also needs the permit of the named previous member, unless this attempt already holds that permit.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures prior_permit_result(previous, instance, admitted, held, needed)))]
pub fn prior_permit_is_needed(
    previous: Option<&str>,
    instance: &str,
    admitted: Option<&str>,
    held: Option<&str>,
) -> bool {
    match (previous, admitted) {
        (Some(owner), Some(_)) if !owner.is_empty() && owner != instance => match held {
            Some(held) => held != owner,
            None => true,
        },
        _ => false,
    }
}

/// Rule — A grant raises a stored nonnegative epoch by exactly one. An epoch that cannot rise to a positive number grants nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures next_epoch_result(epoch, next)))]
pub fn next_epoch(epoch: i64) -> Option<i64> {
    match epoch.checked_add(1) {
        Some(next) if next > 0 => Some(next),
        _ => None,
    }
}

/// Rule — A takeover of a live row names the exact terminated owner. Every other takeover accepts only an expired row.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures takeover_guard_result(live, terminated, previous, names)))]
pub fn takeover_names_owner(live: bool, terminated: bool, previous: Option<&str>) -> bool {
    live && terminated && previous.is_some()
}

/// Rule — Only a confirmed commit finishes an attempt and only a known abort repeats it. An unknown commit never exposes a grant, and every error is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures attempt_step_result(end, step)))]
pub fn attempt_step<E>(end: AttemptEnd<E>) -> AttemptStep<E> {
    match end {
        AttemptEnd::Committed => AttemptStep::Finish,
        AttemptEnd::KnownAbort(error) => AttemptStep::Repeat(error),
        AttemptEnd::Unknown(error) | AttemptEnd::Failed(error) => AttemptStep::Unavailable(error),
    }
}

/// Rule — A renewal that got no permit wrote nothing, so it reports neither a grant nor a failure. After an earlier attempt, and for every other change, the store is unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(unwritten => ensures refused_permit_result(change, earlier, unwritten)))]
pub fn refused_permit_wrote_nothing(change: OwnerChange, earlier: Option<&str>) -> bool {
    match (change, earlier) {
        (OwnerChange::Renew, None) => true,
        _ => false,
    }
}

/// Rule — An Agent is placed only by a named parent that its record repeats and on the shard of that parent.
#[cfg_attr(verus_keep_ghost, verus_spec(placed => ensures stored_placement_result(parent, recorded, shard, expected, placed)))]
pub fn placement_is_stored(parent: &str, recorded: &str, shard: i64, expected: i64) -> bool {
    !parent.is_empty() && recorded == parent && shard == expected
}

/// Rule — A fence holds only if the store matched every owner that the effect names.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures owner_fence_result(matched, owners, holds)))]
pub fn owner_fence_holds(matched: u64, owners: usize) -> bool {
    matched == owners as u64
}

/// Rule — An owner check passes only if the store found the one live member and the one exact owner.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures member_and_owner_result(member, owner, holds)))]
pub fn member_and_owner_match(member: u64, owner: u64) -> bool {
    member == 1 && owner == 1
}
