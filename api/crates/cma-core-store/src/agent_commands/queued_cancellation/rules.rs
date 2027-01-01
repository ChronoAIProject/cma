//! Which observation, source and lane a queued edit or withdrawal may act on.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — A retained receipt answers only the request with the same fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same_intent_rule(retained, requested, same)))]
pub fn same_intent(retained: &str, requested: &str) -> bool {
    retained == requested
}

/// How the stored Agent stands to the Agent that the caller observed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Observation {
    Current,
    /// Compare the stored Agent once more at this earlier revision.
    ComparePrior(u64),
    Stale,
}

// Rule — A withdrawal acts on the Agent that its caller observed. Only the replay of a retained withdrawal during a turn may find the Agent exactly one revision later, and then compares the earlier one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures withdrawal_observation_rule(current, retained, in_turn, observed, stored, result)))]
pub fn withdrawal_observation(
    current: bool,
    retained: bool,
    in_turn: bool,
    observed: u64,
    stored: u64,
) -> Observation {
    if current {
        Observation::Current
    } else if retained && in_turn && observed < stored && stored - observed == 1 {
        Observation::ComparePrior(observed)
    } else {
        Observation::Stale
    }
}

// Rule — The earlier Agent counts only when it equals the observed one in every field and the observation holds for it.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures prior_observation_rule(same_agent, observation, holds)))]
pub fn prior_observation_holds(same_agent: bool, observation: bool) -> bool {
    same_agent && observation
}

// Rule — A message that was written after the expected revision is superseded and stays as it is.
#[cfg_attr(verus_keep_ghost, verus_spec(superseded => ensures source_superseded_rule(expected, stored, superseded)))]
pub fn source_superseded(expected: u64, stored: u64) -> bool {
    expected < stored
}

// Rule — The lane must already have given out the order of the queued message.
#[cfg_attr(verus_keep_ghost, verus_spec(covers => ensures lane_covers_source_rule(last_order, source, covers)))]
pub fn lane_covers_source(last_order: u64, source: u64) -> bool {
    last_order >= source
}

// Rule — The receipt takes the next order of the lane. An order above the range of MongoDB is refused.
#[cfg_attr(verus_keep_ghost, verus_spec(order => ensures receipt_order_rule(last_order, order)))]
pub fn receipt_order(last_order: u64) -> Option<u64> {
    if last_order < i64::MAX as u64 {
        Some(last_order + 1)
    } else {
        None
    }
}

/// Where the receipt of a withdrawal is found.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReceiptPlace {
    pub after_order: i64,
    pub source_revision: i64,
}

// Rule — The receipt of a withdrawal has a later order than its message and names the revision directly before the withdrawn one. A number that MongoDB cannot hold has no receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(place => ensures receipt_place_rule(order, revision, place)))]
pub fn receipt_place(order: u64, revision: u64) -> Option<ReceiptPlace> {
    if order > i64::MAX as u64 || revision == 0 || revision - 1 > i64::MAX as u64 {
        return None;
    }
    Some(ReceiptPlace {
        after_order: order as i64,
        source_revision: (revision - 1) as i64,
    })
}

/// How one transaction of an edit ended without its result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AttemptEnd {
    /// The driver stopped it before the commit.
    Driver { transient: bool, duplicate: bool },
    /// MongoDB aborted the commit.
    CommitAborted,
    /// The commit failed, or its result is unknown.
    CommitUncertain,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NextAttempt {
    /// Let other tasks run, then start a new transaction.
    AfterYield,
    AtOnce,
    Unavailable,
}

// Rule — A new transaction starts only after a transient error, a taken key or an aborted commit. An uncertain commit is reported and never repeated.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures edit_attempt_rule(end, next)))]
pub fn next_attempt(end: AttemptEnd) -> NextAttempt {
    match end {
        AttemptEnd::Driver {
            transient,
            duplicate,
        } => {
            if transient || duplicate {
                NextAttempt::AfterYield
            } else {
                NextAttempt::Unavailable
            }
        }
        AttemptEnd::CommitAborted => NextAttempt::AtOnce,
        AttemptEnd::CommitUncertain => NextAttempt::Unavailable,
    }
}
