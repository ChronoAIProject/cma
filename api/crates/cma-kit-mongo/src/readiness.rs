//! Classify a cached dependency observation against the caller's age limit.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readiness_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readiness<E> {
    Pending,
    Stale,
    Failed(E),
    Ready,
}

// Rule — An observation must exist and still be fresh before its outcome determines readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures readiness_result_rule(observation, max_age, result),
))]
pub fn classify<E>(observation: Option<(u128, Option<E>)>, max_age: u128) -> Readiness<E> {
    let Some((age, failure)) = observation else {
        return Readiness::Pending;
    };
    if age >= max_age {
        return Readiness::Stale;
    }
    match failure {
        Some(reason) => Readiness::Failed(reason),
        None => Readiness::Ready,
    }
}
