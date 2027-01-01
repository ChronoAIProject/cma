#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reconciliation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_value_matches_rule(actual, retained, result)))]
pub fn reconcile_value_matches(actual: Option<&str>, retained: &str) -> bool {
    matches!(actual, Some(actual) if actual == retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_claim_identity_rule(actual, name, uid, result)))]
pub fn reconcile_claim_identity(actual: Option<(&str, &str)>, name: &str, uid: &str) -> bool {
    matches!(actual, Some((actual_name, actual_uid)) if actual_name == name && actual_uid == uid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_published_plan_rule(previous_uid, actual_uid, actual_plan, expected_plan, result)))]
pub fn reconcile_published_plan(
    previous_uid: Option<&str>,
    actual_uid: Option<&str>,
    actual_plan: Option<&str>,
    expected_plan: &str,
) -> bool {
    let same_uid = match (previous_uid, actual_uid) {
        (Some(previous), Some(actual)) => previous == actual,
        (None, None) => true,
        _ => false,
    };
    same_uid && reconcile_value_matches(actual_plan, expected_plan)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reconcile_retained_identity_rule(name, uid, retained_name, retained_uid, result)))]
pub fn reconcile_retained_identity(
    name: &str,
    uid: &str,
    retained_name: &str,
    retained_uid: &str,
) -> bool {
    name == retained_name && uid == retained_uid
}
