//! Eligibility to revisit a legacy reconciliation park.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(eligible => ensures unchecked_reconciliation_park_rule(reason, parked, checked, recheck, eligible)))]
pub fn requires_predecessor_check(
    reason: &str,
    parked: Option<bool>,
    checked: Option<bool>,
    recheck: Option<&str>,
) -> bool {
    parked == Some(true)
        && !(checked == Some(true) && matches!(recheck, Some(stored) if stored == reason))
}
