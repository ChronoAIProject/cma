//! Which Open request a Purge ends, and how a startup waits for its next attempt.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The Open request that the row of a starting Agent stores, with the receiver it was sent to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenPin<'a, P, R> {
    /// The startup ends before it opened its Agent.
    None,
    Stored(&'a P, &'a R),
    Incomplete,
}

/// An Open request is stored together with its receiver or not at all.
#[cfg_attr(verus_keep_ghost, verus_spec(pin =>
    ensures startup_pin_parts_rule(request, receiver, pin),
))]
pub fn open_pin<'a, P, R>(request: Option<&'a P>, receiver: Option<&'a R>) -> OpenPin<'a, P, R> {
    match (request, receiver) {
        (None, None) => OpenPin::None,
        (Some(request), Some(receiver)) => OpenPin::Stored(request, receiver),
        _ => OpenPin::Incomplete,
    }
}

/// What an Open request asked its receiver for.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OpenTarget<'a> {
    pub key: Option<&'a str>,
    pub agent: &'a str,
    pub workspace: &'a str,
    pub worktree: &'a str,
    pub base: Option<&'a str>,
}

/// A Purge ends only the Open request of its own claim, at the receiver that the claim names.
#[cfg_attr(verus_keep_ghost, verus_spec(fits =>
    requires crate::rules::answers_one_result_for(same, receiver.0, receiver.1),
    ensures startup_open_pin_rule(receiver, stored, claimed, same, fits),
))]
pub fn open_pin_fits<R>(
    receiver: (&R, &R),
    stored: &OpenTarget<'_>,
    claimed: &OpenTarget<'_>,
    same: impl FnOnce(&R, &R) -> bool,
) -> bool {
    let key =
        matches!((stored.key, claimed.key), (Some(stored), Some(claimed)) if stored == claimed);
    let base =
        matches!((stored.base, claimed.base), (Some(stored), Some(claimed)) if stored == claimed);
    key && base
        && stored.agent == claimed.agent
        && stored.workspace == claimed.workspace
        && stored.worktree == claimed.worktree
        && same(receiver.0, receiver.1)
}

/// A Purge is sent only for the reservation that this operation wrote, and never for a startup that
/// a refused checkout ends.
#[cfg_attr(verus_keep_ghost, verus_spec(kept =>
    requires stored matches Some(row) ==> crate::rules::answers_one_result_for(same, row, sent),
    ensures startup_reservation_kept_rule(checkout_refused, stored, sent, same, kept),
))]
pub fn reservation_kept<D>(
    checkout_refused: bool,
    stored: Option<&D>,
    sent: &D,
    same: impl FnOnce(&D, &D) -> bool,
) -> bool {
    match stored {
        Some(stored) => !checkout_refused && same(stored, sent),
        None => false,
    }
}

/// A wait never goes past its limit.
#[cfg_attr(verus_keep_ghost, verus_spec(end =>
    ensures startup_wait_rule(requested, limit, end),
))]
pub fn wait_until(requested: i64, limit: i64) -> i64 {
    if requested <= limit {
        requested
    } else {
        limit
    }
}

/// The hold that an earlier attempt of a startup stored.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredHold<'a> {
    pub operation: Option<&'a str>,
    pub origin: Option<i64>,
    pub position: i64,
}

/// What another attempt of a startup does with the log row of its hold.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HoldStep {
    /// The row was written before. The log stays as it is.
    Keep(i64),
    /// The first hold writes its row at this position.
    Append(u64),
    OtherOperation,
    LogFull,
}

/// One startup shows one hold in its log, no matter how often it is tried again.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures startup_hold_step_rule(stored, operation, origin, last, step),
))]
pub fn hold_step(
    stored: Option<StoredHold<'_>>,
    operation: &str,
    origin: i64,
    last: u64,
) -> HoldStep {
    match stored {
        Some(hold) => {
            let own = matches!(hold.operation, Some(stored) if stored == operation)
                && matches!(hold.origin, Some(stored) if stored == origin);
            if own && hold.position > 0 && hold.position as u64 <= last {
                HoldStep::Keep(hold.position)
            } else {
                HoldStep::OtherOperation
            }
        }
        None => match last.checked_add(1) {
            Some(next) => HoldStep::Append(next),
            None => HoldStep::LogFull,
        },
    }
}
