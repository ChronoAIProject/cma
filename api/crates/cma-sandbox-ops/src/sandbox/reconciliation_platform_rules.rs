//! Plain cadence and hint decisions for the platform spend sweep.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_platform_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const EVALUATION_INTERVAL_NS: u128 = 15_000_000_000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpendProbe {
    Cached(bool),
    Evaluate,
}

// Rule — Reuse the recorded hint only before the 15-second interval expires and while the clock has not moved backwards.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures platform_spend_probe_rule(previous, action)))]
pub fn platform_spend_probe(previous: Option<(bool, Option<u128>)>) -> SpendProbe {
    match previous {
        Some((stop, Some(elapsed))) if elapsed < EVALUATION_INTERVAL_NS => SpendProbe::Cached(stop),
        _ => SpendProbe::Evaluate,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpendCompletion<E> {
    Record(bool),
    Retry { stop: bool, error: E },
}

// Rule — A successful read records the current hint, with no policy meaning false. A failed read carries its exact error and preserves the prior hint.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures platform_spend_evaluation_rule(previous, observed, action)))]
pub fn platform_spend_evaluation<E>(
    previous: Option<bool>,
    observed: Result<Option<bool>, E>,
) -> SpendCompletion<E> {
    match observed {
        Ok(Some(stop)) => SpendCompletion::Record(stop),
        Ok(None) => SpendCompletion::Record(false),
        Err(error) => SpendCompletion::Retry {
            stop: previous == Some(true),
            error,
        },
    }
}
