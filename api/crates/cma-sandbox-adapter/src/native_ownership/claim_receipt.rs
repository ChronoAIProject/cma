#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_receipt_spec.rs");

// Rule — Only a present UID equal to the durable receipt can inherit Claim authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == claim_receipt_uid_rule(observed, retained)))]
pub fn claim_receipt_uid_matches(observed: Option<&str>, retained: &str) -> bool {
    observed == Some(retained)
}

// Rule — Assignment can be observed for the first time, but recorded assignments cannot disappear or change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == claim_receipt_assignment_rule(observed, retained)))]
pub fn claim_receipt_assignment_matches(observed: Option<&str>, retained: Option<&str>) -> bool {
    retained.is_none() || observed == retained
}
