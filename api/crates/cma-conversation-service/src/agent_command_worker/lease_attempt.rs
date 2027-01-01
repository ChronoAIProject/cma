//! Decisions for a command renewal against the last confirmed safety window.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lease_attempt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseAttemptBudget {
    Expired,
    Remaining,
    Configured,
}

// Rule — Do not start a renewal at the safety deadline. Limit a reached renewal to the smaller of its bound and the confirmed time.
#[cfg_attr(verus_keep_ghost, verus_spec(budget => ensures lease_attempt_budget_rule(remaining, bound, budget)))]
pub fn lease_attempt_budget(remaining: u128, bound: u128) -> LeaseAttemptBudget {
    if remaining == 0 {
        LeaseAttemptBudget::Expired
    } else if remaining < bound {
        LeaseAttemptBudget::Remaining
    } else {
        LeaseAttemptBudget::Configured
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseTransientReason {
    Timeout,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseReply<Error> {
    Confirmed,
    Transient(LeaseTransientReason),
    Refused(Error),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseReplyAction<Error> {
    ReadConfirmedClock,
    Retry {
        reason: LeaseTransientReason,
        failures: u32,
    },
    Abort(Error),
}

// Rule — Only timeout and unavailable retry. Count that failure once, preserve the reason, and return every definitive refusal exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures lease_reply_action_rule(&observed, previous, &action)))]
pub fn lease_reply_action<Error>(
    observed: LeaseReply<Error>,
    previous: u32,
) -> LeaseReplyAction<Error> {
    match observed {
        LeaseReply::Confirmed => LeaseReplyAction::ReadConfirmedClock,
        LeaseReply::Transient(reason) => LeaseReplyAction::Retry {
            reason,
            failures: previous.saturating_add(1),
        },
        LeaseReply::Refused(error) => LeaseReplyAction::Abort(error),
    }
}

// Rule — Keep the first failed renewal visible at warning level.
#[cfg_attr(verus_keep_ghost, verus_spec(warn => ensures lease_retry_warning_rule(failures, warn)))]
pub fn lease_retry_warning(failures: u32) -> bool {
    failures == 1
}
