//! Interpret the original outcomes of a bounded Ready admission read.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("completion_lookup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CompletionLookup<T> {
    Observed(T),
    StoreFailed,
    TimedOut,
}

// Rule — The durable admission is carried unchanged on a successful observation. A Store failure and an elapsed timer keep distinct outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_lookup_rule(delivery, result)))]
pub fn completion_lookup_result<T, E>(delivery: Result<Result<T, E>, ()>) -> CompletionLookup<T> {
    match delivery {
        Ok(Ok(admission)) => CompletionLookup::Observed(admission),
        Ok(Err(_)) => CompletionLookup::StoreFailed,
        Err(()) => CompletionLookup::TimedOut,
    }
}

/// The three fields of the same observed durable admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletionAdmission {
    pub admitted_at_ms: i64,
    pub desktop: Option<bool>,
    pub machine_included: Option<bool>,
}

// Rule — A present read supplies all three original admission fields. An absent read leaves all three unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_timing_projection_rule(admission, result)))]
pub fn completion_timing_projection(
    admission: Option<CompletionAdmission>,
) -> (Option<i64>, Option<bool>, Option<bool>) {
    match admission {
        Some(value) => (
            Some(value.admitted_at_ms),
            value.desktop,
            value.machine_included,
        ),
        None => (None, None, None),
    }
}
