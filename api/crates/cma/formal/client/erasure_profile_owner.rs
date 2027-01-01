use cma::store::account_erasure::profile_owner_rules::profile_owned_identity;
use vstd::prelude::*;

verus! {

fn owned_profile_identity_cannot_come_from_the_query_alone() {
    let valid = profile_owned_identity("member", Some("member"), Some("sbp_member"));
    let absent_owner = profile_owned_identity("member", None, Some("sbp_member"));
    let foreign = profile_owned_identity("member", Some("stranger"), Some("sbp_member"));
    let invalid_id = profile_owned_identity("member", Some("member"), None);
    let ghost admitted = valid matches Some(id) && id@ == "sbp_member"@;
    assert(admitted && absent_owner is None && foreign is None && invalid_id is None); // checks profile_owned_identity_rule with owned_profile_identity_cannot_come_from_the_query_alone in store::account_erasure::profile_refs::discovery::owned_profile_requires_its_own_scalar_owner_and_identity
}

}
