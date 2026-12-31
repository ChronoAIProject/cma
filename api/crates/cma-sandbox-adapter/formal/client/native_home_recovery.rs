use cma_sandbox_adapter::home_recovery_policy::*;
use vstd::prelude::*;

verus! {

pub fn recovery_requires_the_original_claim_name_and_uid_syntax() {
    let match_name = home_recovery_claim("recorded", "recorded", true);
    let different_name = home_recovery_claim("recorded", "other", true);
    let invalid_uid = home_recovery_claim("recorded", "recorded", false);
    assert(match_name && !different_name && !invalid_uid); // checks home_recovery_claim_rule with native_home_recovery::recovery_requires_the_original_claim_name_and_uid_syntax in native_home_recovery::recovery_matches_the_persisted_origin
}

pub fn recovery_keeps_the_recorded_claim_and_existing_member() {
    let assignment = home_recovery_origin(true, "claim", "claim", "uid", "uid", None, Some("member"));
    let match_member = home_recovery_origin(true, "claim", "claim", "uid", "uid", Some("member"), Some("member"));
    let changed_member = home_recovery_origin(true, "claim", "claim", "uid", "uid", Some("member"), Some("other"));
    let replaced = home_recovery_origin(true, "claim", "claim", "uid", "foreign", None, Some("member"));
    let changed_request = home_recovery_origin(false, "claim", "claim", "uid", "uid", None, None);
    assert(assignment && match_member && !changed_member && !replaced && !changed_request); // checks home_recovery_origin_rule with native_home_recovery::recovery_keeps_the_recorded_claim_and_existing_member in native_home_recovery::recovery_matches_the_persisted_origin
}

}
