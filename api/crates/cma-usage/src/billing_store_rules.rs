//! Driver acknowledgement and transition plans for retained billing claims.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_store_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(applied => ensures billing_claim_write_rule(matched, applied)))]
pub fn billing_claim_write(matched: u64) -> bool {
    matched == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FinishError<'a> {
    Clear,
    RetainOrRecord { uncertain: &'static str, received: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FinishPlan<'a> {
    pub delivered: bool,
    pub error: FinishError<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures billing_finish_rule(error, &plan)))]
pub fn billing_finish(error: Option<&str>) -> FinishPlan<'_> {
    match error {
        None => FinishPlan { delivered: true, error: FinishError::Clear },
        Some(received) => FinishPlan {
            delivered: false,
            error: FinishError::RetainOrRecord { uncertain: "provider_outcome_unknown", received },
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(marker => ensures billing_begin_rule(sending, marker)))]
pub fn billing_begin(sending: bool) -> Option<&'static str> {
    if sending { Some("provider_outcome_unknown") } else { None }
}
