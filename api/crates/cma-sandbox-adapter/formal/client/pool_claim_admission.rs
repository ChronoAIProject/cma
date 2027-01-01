use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_sandbox_adapter::pool_claim_admission::{
    pool_claim_authority_allowed, pool_claim_pull_secrets_valid, PoolClaimAuthority,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn claim_admission_checks_the_entire_pull_secret_list(labels: &[String]) {
    let valid = pool_claim_pull_secrets_valid(labels);
    let empty = pool_claim_pull_secrets_valid(&[]);
    assert(empty && (valid ==> forall |i: int| 0 <= i < labels@.len() ==> dns_label_rule((#[trigger] labels@[i]).spec_bytes()))); // checks pool_claim_pull_secrets_rule with pool_claim_admission::claim_admission_checks_the_entire_pull_secret_list in pool_management_plan::claim_authority_refuses_a_bad_pull_secret_in_either_position
}

pub fn claim_admission_keeps_the_actual_binding_names() {
    proof { reveal_strlit("service"); reveal_strlit("pool"); reveal_strlit("uid"); reveal_strlit("template"); reveal_strlit(""); }
    let base = PoolClaimAuthority {
        runtime_generation: 1, home_matches: true, digest_valid: true,
        service_account: "service", runtime_class: None, pull_secrets: &[],
        pool_name: "pool", pool_uid: "uid", template_name: "template", template_uid: "uid",
    };
    let accepted = pool_claim_authority_allowed(base);
    let zero = pool_claim_authority_allowed(PoolClaimAuthority { runtime_generation: 0, ..base });
    let missing_uid = pool_claim_authority_allowed(PoolClaimAuthority { template_uid: "", ..base });
    let wrong_home = pool_claim_authority_allowed(PoolClaimAuthority { home_matches: false, ..base });
    assert(accepted && !zero && !missing_uid && !wrong_home); // checks pool_claim_authority_rule with pool_claim_admission::claim_admission_keeps_the_actual_binding_names in pool_management_plan::claim_authority_refuses_a_bad_pull_secret_in_either_position
}

}
