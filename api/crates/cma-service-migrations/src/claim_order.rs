#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures super::claim_order_rule(completed, followup, result)))]
pub fn check_completion_for_claim(completed: bool, followup: bool) -> crate::Result<()> {
    match (completed, followup) {
        (true, false) => Err("migration already completed; rerun status"),
        (false, true) => Err("migration completion is required before follow-up preparation"),
        _ => Ok(()),
    }
}
