//! Admission limits for read-only binding observations.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_diagnostic_rules_spec.rs");

// Rule — An observation may be at most five seconds old and has at most the configured number of holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_sample_rule(observed, now_ms, holds, maximum, result)))]
pub fn sample_allowed(observed: u64, now_ms: u64, holds: usize, maximum: usize) -> bool {
    let now = now_ms / 1000;
    observed <= now && now - observed <= 5 && holds <= maximum
}

// Rule — Admit one distinct hold with valid identity, chronology and phase evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_hold_rule(distinct, attempts, first, observed, retry, deferred, result)))]
pub fn hold_allowed(
    distinct: bool,
    attempts: u32,
    first: u64,
    observed: u64,
    retry: Option<u64>,
    deferred: bool,
) -> bool {
    distinct
        && attempts > 0
        && first <= observed
        && match retry {
            Some(retry) => deferred && retry <= observed.saturating_add(301),
            None => !deferred,
        }
}

// Rule — Preserve a prefix of the measured holds across all reporters and stop at the first overflow.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_report_budget_rule(remaining, bytes, result)))]
pub fn reserve_hold_bytes(remaining: Option<usize>, bytes: usize) -> Option<usize> {
    remaining?.checked_sub(bytes)?.checked_sub(1)
}
