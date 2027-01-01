//! Admission limits for the local qualification registries.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("admission_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MAX_ARMS: usize = 32;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const MAX_ATTEMPTS: u8 = 12;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const CONTROL_LIFETIME_NS: u64 = 30_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const POOL_DEFAULT_HOLD_NS: u64 = 30_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const POOL_MAX_HOLD_NS: u64 = 180_000_000_000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(crate) const POOL_MAX_REACH_NS: u64 = 960_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum ArmError {
    #[cfg_attr(not(verus_keep_ghost), error("checkpoint lifetime is out of bounds"))]
    InvalidLifetime,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("a checkpoint for this request is already armed")
    )]
    AlreadyArmed,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("qualification checkpoint capacity reached")
    )]
    AtCapacity,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("captured authority belongs to a different Agent")
    )]
    WrongAgent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum WarmPoolArmError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("failpoint reach window or hold is out of bounds")
    )]
    InvalidLifetime,
    #[cfg_attr(not(verus_keep_ghost), error("failpoint selector is empty"))]
    EmptySelector,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("this failpoint is already armed for the selector")
    )]
    AlreadyArmed,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("qualification checkpoint capacity reached")
    )]
    AtCapacity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == lifetime_rule(ns)))]
pub(crate) fn valid_lifetime(ns: u128) -> bool {
    ns > 0 && ns <= CONTROL_LIFETIME_NS as u128
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == digest_rule(left, right)))]
pub(crate) fn same_digest(left: [u8; 32], right: [u8; 32]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= 32,
            forall|i: int| 0 <= i < index ==> #[trigger] left@[i] == right@[i],
        decreases 32 - index
    ))]
    while index < 32 {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Check ownership before time, before the registry is locked or pruned.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == control_rule(agent, owner, ns)))]
pub(crate) fn control_preflight(
    agent: [u8; 32],
    owner: Option<[u8; 32]>,
    ns: u128,
) -> Result<(), ArmError> {
    if let Some(owner) = owner {
        if !same_digest(agent, owner) {
            return Err(ArmError::WrongAgent);
        }
    }
    if !valid_lifetime(ns) {
        return Err(ArmError::InvalidLifetime);
    }
    Ok(())
}

/// Inspect the live registry after expired entries have been removed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Slot {
    Available,
    Duplicate,
    Full,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == slot_rule(duplicate, count)))]
pub(crate) fn slot(duplicate: bool, count: usize) -> Slot {
    if duplicate {
        Slot::Duplicate
    } else if count >= MAX_ARMS {
        Slot::Full
    } else {
        Slot::Available
    }
}

/// The optional hold defaults to thirty seconds. Preserve sub-millisecond durations.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == pool_rule(reach_ns, hold_ns, selector_bytes)))]
pub(crate) fn pool_preflight(
    reach_ns: u128,
    hold_ns: Option<u128>,
    selector_bytes: usize,
) -> Result<u64, WarmPoolArmError> {
    let hold = hold_ns.unwrap_or(POOL_DEFAULT_HOLD_NS as u128);
    if reach_ns == 0
        || reach_ns > POOL_MAX_REACH_NS as u128
        || hold == 0
        || hold > POOL_MAX_HOLD_NS as u128
    {
        return Err(WarmPoolArmError::InvalidLifetime);
    }
    if selector_bytes == 0 {
        return Err(WarmPoolArmError::EmptySelector);
    }
    Ok(hold as u64)
}

/// A revoke fault consumes one attempt only while the arm still has time left.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == attempt_rule(disarmed, attempts, remaining_ns)))]
pub(crate) fn next_attempt(disarmed: bool, attempts: u8, remaining_ns: u128) -> Option<u8> {
    if disarmed || attempts >= MAX_ATTEMPTS || remaining_ns == 0 {
        None
    } else {
        Some(attempts + 1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum RevokeCase {
    Stale,
    Invalid,
}
