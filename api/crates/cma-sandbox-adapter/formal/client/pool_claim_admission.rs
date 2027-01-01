use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use cma_sandbox_adapter::pool_claim_admission::{
    pool_claim_authority_allowed, pool_claim_pull_secrets_valid, PoolClaimAuthority,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn claim_admission_checks_the_entire_pull_secret_list(labels: &[&str]) {
    let valid = pool_claim_pull_secrets_valid(labels);
    let empty = pool_claim_pull_secrets_valid(&[]);
    assert(empty && (valid ==> forall |i: int| 0 <= i < labels@.len() ==> dns_label_rule((#[trigger] labels@[i]).spec_bytes()))); // checks pool_claim_pull_secrets_rule with pool_claim_admission::claim_admission_checks_the_entire_pull_secret_list in pool_management_plan::claim_authority_refuses_a_bad_pull_secret_in_either_position
}

pub fn claim_admission_keeps_the_actual_binding_names() {
    proof {
        reveal_strlit("a");
        reveal_strlit("");
        let bytes = "a".spec_bytes();
        assert("a".spec_bytes().len() == 1) by (compute);
        assert("a".spec_bytes()[0] == 97) by (compute);
        assert("".spec_bytes().len() == 0) by (compute);
        assert forall |i: int| 0 <= i < bytes.len() implies
            cma_runtime_wire::agent_sandbox::model::lower_alphanumeric(#[trigger] bytes[i])
                || bytes[i] == 45 by {
            assert(i == 0);
        }
        assert(dns_label_rule(bytes));
    }
    let base = PoolClaimAuthority {
        runtime_generation: 1, home_matches: true, digest_valid: true,
        service_account: "a", runtime_class: None, pull_secrets: &[],
        pool_name: "a", pool_uid: "a", template_name: "a", template_uid: "a",
    };
    let accepted = pool_claim_authority_allowed(base);
    let zero = pool_claim_authority_allowed(PoolClaimAuthority { runtime_generation: 0, ..base });
    let missing_uid = pool_claim_authority_allowed(PoolClaimAuthority { template_uid: "", ..base });
    let wrong_home = pool_claim_authority_allowed(PoolClaimAuthority { home_matches: false, ..base });
    assert(accepted && !zero && !missing_uid && !wrong_home); // checks pool_claim_authority_rule with pool_claim_admission::claim_admission_keeps_the_actual_binding_names in pool_management_plan::claim_authority_refuses_a_bad_pull_secret_in_either_position
}

}
