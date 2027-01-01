use cma_sandbox_contract::warm_pool_qualification::{claim_created_plan, CreatedClaim};
use vstd::prelude::*;

verus! {

pub fn check_claim_created_plan() {
    let claim = CreatedClaim {
        claim_key: "claim-key",
        claim_name: "claim-name",
        claim_uid: "claim-uid",
        sandbox_id: "sandbox",
        pool_id: "pool",
        op_id: "operation",
        op_fence: 29,
    };
    let absent = claim_created_plan(claim, false);
    let selected = claim_created_plan(claim, true);
    let ghost exact = selected.is_some()
        && selected.unwrap().claim_key == "claim-key"
        && selected.unwrap().claim_name == "claim-name"
        && selected.unwrap().claim_uid == "claim-uid"
        && selected.unwrap().sandbox_id == "sandbox"
        && selected.unwrap().pool_id == "pool"
        && selected.unwrap().op_id == "operation"
        && selected.unwrap().op_fence == 29;
    assert(absent.is_none() && exact); // checks claim_created_plan_rule with warm_pool_qualification_client::check_claim_created_plan in warm_pool_qualification::one_observer_receives_the_exact_created_claim
}

}
