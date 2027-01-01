#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_value_matches_rule(actual, retained, result)))]
pub fn reconcile_value_matches(actual: Option<&str>, retained: &str) -> bool {
    matches!(actual, Some(actual) if actual == retained)
}
