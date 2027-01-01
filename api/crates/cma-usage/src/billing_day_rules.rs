//! Calendar boundaries for immutable provider usage records.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_day_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]

const UTC_DAY_SECONDS: u64 = 86_400;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BillingDaySlice {
    pub from: u64,
    pub to: u64,
    pub timestamp: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(slice =>
    requires from <= i64::MAX as u64,
    ensures billing_day_slice_rule(from, end, slice)
))]
pub fn billing_day_slice(from: u64, end: u64) -> Option<BillingDaySlice> {
    if from >= end {
        return None;
    }
    let day = from / UTC_DAY_SECONDS;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        ::vstd::arithmetic::div_mod::lemma_fundamental_div_mod(from as int, 86_400);
        assert(day as int * 86_400 <= from as int);
    }
    let midnight = (day + 1) * UTC_DAY_SECONDS;
    let to = end.min(midnight);
    Some(BillingDaySlice { from, to, timestamp: to - 1 })
}
