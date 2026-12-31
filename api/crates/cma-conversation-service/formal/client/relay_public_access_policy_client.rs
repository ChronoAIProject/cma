use cma_conversation_service::relay_public_access_policy::relay_public_refusal_code;
use vstd::prelude::*;

verus! {

pub fn check_relay_public_refusal_code() {
    let anonymous = relay_public_refusal_code(401);
    let forbidden = relay_public_refusal_code(403);
    let changed = relay_public_refusal_code(409);
    let unavailable = relay_public_refusal_code(503);
    assert(anonymous@ == "authentication_required"@ && forbidden@ == "resource_forbidden"@); // checks relay_public_refusal_code_rule with check_relay_public_refusal_code in relay_public_access_policy::preserves_the_literal_problem_code_for_each_status
    assert(changed@ == "resource_access_changed"@ && unavailable@ == "resource_access_unavailable"@);
}

}
