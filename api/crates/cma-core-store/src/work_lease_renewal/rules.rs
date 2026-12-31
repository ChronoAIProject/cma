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

/// Which rows get the short term.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TermCap {
    Always,
    Protocol(&'static str),
}

/// How MongoDB joins the requested time, its own clock and the stored expiry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct DeadlinePlan {
    pub cap: TermCap,
    pub capped: &'static str,
    pub term_seconds: u64,
    pub kept: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures deadline_plan_rule(short, term_seconds, plan)))]
pub fn deadline_plan(short: bool, term_seconds: u64) -> DeadlinePlan {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_strlit("$min"); reveal_strlit("$max"); }
    DeadlinePlan {
        cap: match renewal_deadline(short) {
            RenewalDeadline::Short => TermCap::Always,
            // A compatible OFF caller cannot bypass a retained short-claim floor
            // through the older expiry-only API. Never-activated rows stay legacy.
            RenewalDeadline::Legacy => TermCap::Protocol("renewed_v1"),
        },
        capped: "$min",
        term_seconds,
        kept: "$max",
    }
}
