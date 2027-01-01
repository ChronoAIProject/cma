use cma_sandbox_adapter::v2_claim_ownership_policy::v2_has_foreign_claim_controller;
use vstd::prelude::*;

verus! {

pub fn check_foreign_claim_anywhere_in_the_original_list() {
    proof {
        reveal_strlit("api");
        reveal_strlit("other-api");
        reveal_strlit("SandboxClaim");
        reveal_strlit("original");
        reveal_strlit("foreign");
        reveal_strlit("");
    }
    let original = ("api", "SandboxClaim", "original", Some(true));
    let foreign = ("api", "SandboxClaim", "foreign", Some(true));
    let not_controller = ("api", "SandboxClaim", "foreign", Some(false));
    let empty_uid = ("api", "SandboxClaim", "", Some(true));
    let other_api = ("other-api", "SandboxClaim", "foreign", Some(true));
    let foreign_first = v2_has_foreign_claim_controller("api", "original", &[foreign, original]);
    let foreign_last = v2_has_foreign_claim_controller("api", "original", &[original, foreign]);
    let unrelated = v2_has_foreign_claim_controller(
        "api", "original", &[original, not_controller, empty_uid, other_api],
    );
    assert(foreign_first && foreign_last && !unrelated); // checks v2_foreign_claim_controller_rule with native_v2_claim_ownership::check_foreign_claim_anywhere_in_the_original_list in native_v2_claim_ownership::member_owner_keeps_the_actual_claim_uid_and_reference_kind
}

}
