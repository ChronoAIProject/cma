//! Numeric and deadline choices for the existing ordinary lease renewal.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_millis_rule(seconds, result)))]
pub fn renewal_expiry_millis(seconds: Option<u64>) -> Option<i64> {
    match seconds {
        Some(seconds) if seconds <= i64::MAX as u64 / 1_000 => Some((seconds * 1_000) as i64),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RenewalDeadline {
    Short,
    Legacy,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures renewal_deadline_rule(short, result)))]
pub fn renewal_deadline(short: bool) -> RenewalDeadline {
    if short {
        RenewalDeadline::Short
    } else {
        RenewalDeadline::Legacy
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_remaining_rule(remaining, result)))]
pub fn legacy_remaining_millis(remaining: i64) -> u64 {
    if remaining < 0 {
        0
    } else {
        remaining as u64
    }
}
