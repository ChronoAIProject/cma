#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("worker_renew_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RenewalDeadline {
    Scheduled,
    ConfirmedSafetyDeadline,
}

// Rule — Schedule against the earlier of the nominal interval and the confirmed safety deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scheduled_renewal_rule(remaining_ns, interval_ns, result)))]
pub fn scheduled_renewal(remaining_ns: u128, interval_ns: u128) -> RenewalDeadline {
    if remaining_ns < interval_ns {
        RenewalDeadline::ConfirmedSafetyDeadline
    } else {
        RenewalDeadline::Scheduled
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RenewalUpdate {
    Expired,
    Keep,
    Extend,
}

// Rule — A reply after the confirmed cutoff cannot restore the claim. A timely reply can only extend it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completed_renewal_rule(confirmed_ns, renewed_ns, result)))]
pub fn completed_renewal(confirmed_ns: u128, renewed_ns: u128) -> RenewalUpdate {
    if confirmed_ns == 0 {
        RenewalUpdate::Expired
    } else if renewed_ns > confirmed_ns {
        RenewalUpdate::Extend
    } else {
        RenewalUpdate::Keep
    }
}
