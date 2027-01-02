use cma_sandbox_domain::lease::startup_claim_scope::*;
use vstd::prelude::*;

verus! {

fn a_member_looks_only_inside_its_own_scope() {
    proof { reveal_strlit(""); reveal_strlit("m"); reveal_strlit("nn"); reveal_strlit("uuu"); }
    let scope = ClaimScope { placed: true, protocol: 3, member: "m", local: Some("m") };
    let own = claim_scope_admits(&scope, 3, "uuu");
    let alone = claim_scope_admits(&ClaimScope { local: None, ..scope }, 3, "uuu");
    let outside = claim_scope_admits(&ClaimScope { placed: false, ..scope }, 3, "uuu");
    let older = claim_scope_admits(&scope, 4, "uuu");
    let unnamed = claim_scope_admits(&ClaimScope { member: "", local: None, ..scope }, 3, "uuu");
    let sentinel = claim_scope_admits(&ClaimScope { member: "uuu", local: None, ..scope }, 3, "uuu");
    let other = claim_scope_admits(&ClaimScope { local: Some("nn"), ..scope }, 3, "uuu");
    assert(own && alone && !outside && !older && !unnamed && !sentinel && !other); // checks startup_scope_rule with startup_claim_scope_client::a_member_looks_only_inside_its_own_scope in startup_claim_scope::a_member_looks_only_inside_its_own_scope
}

}
