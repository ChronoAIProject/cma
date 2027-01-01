//! Decide who gets the read custody of an Agent, and which members a takeover fences.
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::Membership;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

use crate::agent_observation_lease::custody_rules::{serving_index, LeaseFacts, LeaseRefusal};

// Rule — The first attempt starts at once. Each later one waits twice as long as the one before, from ten milliseconds on.
#[cfg_attr(verus_keep_ghost, verus_spec(delay => ensures observer_delay_rule(attempt, delay)))]
pub fn acquisition_delay(attempt: usize) -> Option<u64> {
    match attempt {
        0 => None,
        1 => Some(10),
        2 => Some(20),
        3 => Some(40),
        _ => Some(80),
    }
}

// Rule — A repetition starts only before the end of the wait.
#[cfg_attr(verus_keep_ghost, verus_spec(late => ensures observer_late_rule(timed_out, past, late)))]
pub fn acquisition_late(timed_out: bool, past: bool) -> bool {
    timed_out || past
}

// Rule — A concurrent winner is refused for another incarnation. It is used only while its lease lives and its member serves reads.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observer_winner_rule(lease, created_at, membership, result)))]
pub fn winner_usable(
    lease: &LeaseFacts<'_>,
    created_at: &str,
    membership: &Membership,
) -> Result<bool, LeaseRefusal> {
    if lease.created_at != created_at {
        return Err(LeaseRefusal::Incarnation);
    }
    Ok(lease.expires > membership.now_ms && serving_index(lease.instance_id, membership).is_some())
}

// Rule — Only a takeover needs the write admission of members: the former holder first, then the new one.
#[cfg_attr(verus_keep_ghost, verus_spec(members => ensures observer_members_rule(holder, instance, members)))]
pub fn members_to_admit<T>(holder: Option<T>, instance: T) -> Option<(T, T)> {
    match holder {
        Some(holder) => Some((holder, instance)),
        None => None,
    }
}

/// Why an attempt wrote no lease.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AcquisitionFailure {
    Read,
    MemberUnavailable,
    /// The server confirmed that it ended the transaction.
    Aborted,
    Driver,
}

// Rule — Only an attempt that the server confirmed as aborted is repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(repeats => ensures observer_repeat_rule(failure, repeats)))]
pub fn acquisition_repeats(failure: AcquisitionFailure) -> bool {
    matches!(failure, AcquisitionFailure::Aborted)
}

// Rule — A committed lease is given out, a known abort gives none, and an unknown or failed commit keeps its error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observer_commit_rule(outcome, row, result)))]
pub fn acquired<T, E>(outcome: CommitResolution<E>, row: T) -> Result<Option<T>, E> {
    match outcome {
        CommitResolution::Committed => Ok(Some(row)),
        CommitResolution::Retry(_) => Ok(None),
        CommitResolution::Unknown(error) => Err(error),
        CommitResolution::Failed(error) => Err(error),
    }
}

/// Where an acquisition starts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyStart {
    Use,
    Create,
    Disappeared,
}

// Rule — A stored lease is used. A missing one is created, but never in the place of the lease that a takeover named.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures observer_start_rule(stored, replaces, start)))]
pub fn custody_start(stored: bool, replaces: bool) -> CustodyStart {
    if stored {
        CustodyStart::Use
    } else if replaces {
        CustodyStart::Disappeared
    } else {
        CustodyStart::Create
    }
}

// Rule — A lease belongs to the claim only for the same incarnation and with an epoch that can still be counted up.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures observer_claim_rule(stored, created_at, epoch, fits)))]
pub fn claim_fits(stored: &str, created_at: &str, epoch: u64) -> bool {
    stored == created_at && epoch < i64::MAX as u64
}

/// What an acquisition does with the lease that it read.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CustodyUse {
    Keep,
    AskHolder,
    Acquire,
}

// Rule — An ended lease is acquired. A live one is kept, unless it is exactly the one that the claim wants to replace; then its holder is asked.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures observer_use_rule(live, named, step)))]
pub fn custody_use(live: bool, named: bool) -> CustodyUse {
    if !live {
        CustodyUse::Acquire
    } else if named {
        CustodyUse::AskHolder
    } else {
        CustodyUse::Keep
    }
}

/// What a takeover does with the former holder.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HolderStep {
    Keep,
    Fence,
    Absent,
}

// Rule — A holder that serves reads keeps its lease. One that no longer serves is fenced, and one that is not registered needs no fence.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures observer_holder_rule(serving, step)))]
pub fn holder_step(serving: Option<bool>) -> HolderStep {
    match serving {
        Some(true) => HolderStep::Keep,
        Some(false) => HolderStep::Fence,
        None => HolderStep::Absent,
    }
}

// Rule — A member is in the needed state only when it is registered and its state is the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures observer_state_rule(serving, needed, same)))]
pub fn member_in_state(serving: Option<bool>, needed: bool) -> bool {
    match serving {
        Some(serving) => serving == needed,
        None => false,
    }
}

// Rule — Only a member with exactly this protocol takes part.
#[cfg_attr(verus_keep_ghost, verus_spec(supported => ensures observer_protocol_rule(protocol, own, supported)))]
pub fn protocol_supported(protocol: u32, own: u32) -> bool {
    protocol == own
}

// Rule — A registered member serves reads while its registration lives and it is not draining.
#[cfg_attr(verus_keep_ghost, verus_spec(serves => ensures observer_serves_rule(live, draining, serves)))]
pub fn observer_serves(live: bool, draining: bool) -> bool {
    live && !draining
}

/// The side of a takeover that a member fence protects.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MemberFence {
    Destination,
    Source,
}

// Rule — A serving member is fenced as the destination of a takeover, and one that no longer serves as its source. Each fence has its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(fence => ensures observer_fence_rule(serving, fence)))]
pub fn member_fence(serving: bool) -> (MemberFence, &'static str) {
    if serving {
        (MemberFence::Destination, "observation_takeover_destination")
    } else {
        (MemberFence::Source, "observation_takeover_source")
    }
}

// Rule — A member is fenced only when exactly its row was written.
#[cfg_attr(verus_keep_ghost, verus_spec(fenced => ensures observer_fenced_rule(matched, fenced)))]
pub fn member_fenced(matched: u64) -> bool {
    matched == 1
}

/// When the lease may be written.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cadence {
    /// The next refresh is due within one lease.
    Refresh,
    /// The same, and the lease has ended.
    RefreshAfterEnd,
}

// Rule — Only a takeover may write a lease that has not ended.
#[cfg_attr(verus_keep_ghost, verus_spec(cadence => ensures observer_cadence_rule(takeover, cadence)))]
pub fn cadence(takeover: bool) -> Cadence {
    if takeover {
        Cadence::Refresh
    } else {
        Cadence::RefreshAfterEnd
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AcquisitionIdentity<'a> {
    pub agent: &'a str,
    pub created_at: &'a str,
    pub holder: &'a str,
    pub epoch: u64,
}

// Rule — Advancing a stored custody epoch uses its immediate successor within the signed storage range.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures observation_acquisition_epoch_rule(previous, next)))]
pub fn acquisition_epoch(previous: u64) -> Option<u64> {
    if previous < i64::MAX as u64 {
        Some(previous + 1)
    } else {
        None
    }
}

// Rule — Acquisition confirms only the selected Agent, its creation, the new holder and exact epoch with a cleared round.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures observation_acquisition_postimage_rule(actual, expected, round, exact)))]
pub fn acquisition_postimage(
    actual: &AcquisitionIdentity<'_>,
    expected: &AcquisitionIdentity<'_>,
    round: &str,
) -> bool {
    actual.agent == expected.agent
        && actual.created_at == expected.created_at
        && actual.holder == expected.holder
        && actual.epoch == expected.epoch
        && round.is_empty()
}

// Rule — An acquired observer ends one lease duration after the server's write time and keeps the later of its previous refresh and the one-second floor.
#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures observation_acquisition_clock_rule(now, previous_refresh, expires, refresh, duration, exact)))]
pub fn acquisition_clock(
    now: i64,
    previous_refresh: i64,
    expires: i64,
    refresh: i64,
    duration: i64,
) -> bool {
    let floor = now as i128 + 1000;
    let refresh = refresh as i128;
    expires as i128 == now as i128 + duration as i128
        && refresh >= floor
        && refresh >= previous_refresh as i128
        && (refresh == floor || refresh == previous_refresh as i128)
}
