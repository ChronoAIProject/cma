//! Decisions after observing the lease clock or a lost billing claim.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_lease_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(now => ensures billing_lease_clock_rule(wall, elapsed, now)))]
pub fn billing_lease_clock(wall: i64, elapsed: u64) -> i64 {
    let elapsed = if elapsed <= i64::MAX as u64 {
        elapsed as i128
    } else {
        elapsed as i128 - 18_446_744_073_709_551_616_i128
    };
    let sum = wall as i128 + elapsed;
    if sum > i64::MAX as i128 {
        i64::MAX
    } else if sum < i64::MIN as i128 {
        i64::MIN
    } else {
        sum as i64
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures billing_claim_loss_rule(post_started, error)))]
pub fn billing_claim_loss(post_started: bool) -> &'static str {
    if post_started {
        "provider_outcome_unknown"
    } else {
        "billing_claim_lost"
    }
}
