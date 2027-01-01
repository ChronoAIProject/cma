//! Classify the original runtime canary admission results.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_canary_admission_rules_spec.rs");

// Rule — The existing canary write failure selects its original public disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_write_refusal_rule(failure, result)))]
pub fn runtime_canary_write_refusal(failure: RuntimeCanaryWriteFailure) -> RuntimeCanaryRefusal {
    use RuntimeCanaryRefusal as Refusal;
    use RuntimeCanaryWriteFailure as Failure;
    match failure {
        Failure::Closed => Refusal::Closed,
        Failure::Refused => Refusal::Conflict,
        Failure::OwnerUnavailable => Refusal::Forbidden,
        Failure::Store | Failure::Driver | Failure::Unresolved => Refusal::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryWriteFailure {
    Closed,
    Refused,
    OwnerUnavailable,
    Store,
    Driver,
    Unresolved,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryRefusal {
    Closed,
    Conflict,
    Forbidden,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryRedemption<'a> {
    Created(&'a str),
    Retained(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuntimeCanaryDispatch<'a> {
    Schedule(&'a str),
    ResumeThenSchedule(&'a str),
}

// Rule — Newly created operations schedule immediately. A retained redemption
// resumes the exact recorded operation before it schedules.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_canary_dispatch_rule(redemption, result)))]
pub fn runtime_canary_dispatch(
    redemption: RuntimeCanaryRedemption<'_>,
) -> RuntimeCanaryDispatch<'_> {
    match redemption {
        RuntimeCanaryRedemption::Created(id) => RuntimeCanaryDispatch::Schedule(id),
        RuntimeCanaryRedemption::Retained(id) => RuntimeCanaryDispatch::ResumeThenSchedule(id),
    }
}
